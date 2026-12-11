use std::time::Duration;

use crate::error::IdxError;
use crate::http::Timeouts;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
const SOURCE: &str = "IPOT (indopremier.com)";
/// Tries per request on HTTP 404. In some stretches of seconds the server
/// answers its own nginx 404 page to a third or more of requests and then
/// recovers (an unknown ticker is a 200, not a 404).
const ATTEMPTS: u32 = 5;
const SERVER_ERROR_ATTEMPTS: u32 = 2;
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct IpotClient {
    agent: ureq::Agent,
}

impl IpotClient {
    pub(super) fn new() -> Self {
        Self::with_timeouts(Timeouts::api(TIMEOUT))
    }

    fn with_timeouts(timeouts: Timeouts) -> Self {
        Self {
            agent: crate::http::agent(timeouts),
        }
    }

    pub(super) fn fetch_html(&self, url: &str) -> Result<String, IdxError> {
        self.fetch_html_with(url, SERVER_ERROR_ATTEMPTS)
    }

    pub(super) fn probe_html(&self, url: &str) -> Result<String, IdxError> {
        self.fetch_html_with(url, 1)
    }

    fn fetch_html_with(&self, url: &str, server_error_attempts: u32) -> Result<String, IdxError> {
        let mut pause = FIRST_PAUSE;
        for attempt in 1..=ATTEMPTS {
            if attempt > 1 {
                std::thread::sleep(pause);
                pause *= 2;
            }
            let response = self
                .agent
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("Accept", "text/html")
                .call();
            match response {
                Ok(ok) => return ok.into_body().read_to_string().map_err(request_error),
                Err(ureq::Error::StatusCode(429)) => {
                    crate::telemetry::rate_limited_response("ipot");
                    return Err(IdxError::RateLimited);
                }
                Err(ureq::Error::StatusCode(code)) if code >= 500 => {
                    if attempt >= server_error_attempts {
                        return Err(server_down(code, attempt));
                    }
                }
                Err(ureq::Error::StatusCode(404)) => {}
                Err(err) => return Err(request_error(err)),
            }
        }
        Err(IdxError::Http(format!(
            "{SOURCE} answered HTTP 404 on {ATTEMPTS} tries"
        )))
    }
}

fn server_down(code: u16, tries: u32) -> IdxError {
    let tries = match tries {
        1 => "1 try".to_string(),
        n => format!("{n} tries"),
    };
    IdxError::ProviderUnavailable(Some(format!(
        "{SOURCE} answered HTTP {code} on {tries}; its server is down, try again later"
    )))
}

fn request_error(err: ureq::Error) -> IdxError {
    match err {
        ureq::Error::Timeout(_) => IdxError::ProviderUnavailable(Some(format!(
            "{SOURCE}: request timed out; try again later"
        ))),
        ureq::Error::StatusCode(code) => IdxError::Http(format!("{SOURCE} answered HTTP {code}")),
        other => IdxError::Http(format!("{SOURCE}: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    enum Answer {
        Status(&'static str),
        Page(&'static str),
        Silence,
    }

    fn serve_kept_alive() -> (String, Receiver<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/data.php", listener.local_addr().unwrap());
        let (connections, accepted) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                connections.send(()).unwrap();
                std::thread::spawn(move || {
                    let mut writer = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    loop {
                        let mut line = String::new();
                        loop {
                            line.clear();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            if line == "\r\n" {
                                break;
                            }
                        }
                        let reply = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                        if writer.write_all(reply.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (url, accepted)
    }

    fn serve(script: Vec<Answer>) -> (String, Receiver<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/data.php", listener.local_addr().unwrap());
        let (requests, received) = channel();
        std::thread::spawn(move || {
            let mut held: Vec<TcpStream> = Vec::new();
            for (served, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                requests.send(()).unwrap();
                let answer = script.get(served).or(script.last()).unwrap();
                let reply = match answer {
                    Answer::Status(status) => {
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    }
                    Answer::Page(body) => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    ),
                    Answer::Silence => {
                        held.push(stream);
                        continue;
                    }
                };
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (url, received)
    }

    #[test]
    fn a_bad_gateway_is_tried_twice_then_reads_as_provider_unavailable() {
        let (url, requests) = serve(vec![Answer::Status("502 Bad Gateway")]);
        let err = IpotClient::new().fetch_html(&url).unwrap_err();
        assert_eq!(
            requests.try_iter().count(),
            SERVER_ERROR_ATTEMPTS as usize,
            "a down server must not cost five tries per request"
        );
        assert!(
            matches!(err, IdxError::ProviderUnavailable(Some(_))),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            "provider unavailable: IPOT (indopremier.com) answered HTTP 502 on 2 tries; its \
             server is down, try again later"
        );
    }

    #[test]
    fn a_probe_takes_the_first_bad_gateway_as_the_answer() {
        let (url, requests) = serve(vec![Answer::Status("502 Bad Gateway")]);
        let err = IpotClient::new().probe_html(&url).unwrap_err();
        assert_eq!(requests.try_iter().count(), 1);
        assert!(
            matches!(err, IdxError::ProviderUnavailable(Some(_))),
            "{err:?}"
        );
        assert!(err.to_string().contains("HTTP 502 on 1 try;"), "{err}");
    }

    #[test]
    fn a_probe_still_rides_out_a_passing_nginx_404() {
        let (url, requests) = serve(vec![Answer::Status("404 Not Found"), Answer::Page("ok")]);
        assert_eq!(IpotClient::new().probe_html(&url).unwrap(), "ok");
        assert_eq!(requests.try_iter().count(), 2);
    }

    #[test]
    fn one_client_reuses_its_connection_across_requests() {
        let (url, connections) = serve_kept_alive();
        let client = IpotClient::new();
        for _ in 0..3 {
            assert_eq!(client.fetch_html(&url).unwrap(), "ok");
        }
        assert_eq!(
            connections.try_iter().count(),
            1,
            "a kept client pays one connect (and TLS handshake) for every request"
        );
    }

    #[test]
    fn a_timeout_reads_as_provider_unavailable_in_plain_words() {
        let (url, requests) = serve(vec![Answer::Silence]);
        let client = IpotClient::with_timeouts(Timeouts {
            connect: Duration::from_secs(5),
            recv_body: Some(Duration::from_secs(5)),
            overall: Duration::from_millis(300),
        });
        let err = client.fetch_html(&url).unwrap_err();
        assert_eq!(requests.try_iter().count(), 1, "a timeout is not retried");
        assert!(
            matches!(err, IdxError::ProviderUnavailable(Some(_))),
            "{err:?}"
        );
        let message = err.to_string();
        assert!(
            message.contains("IPOT (indopremier.com): request timed out"),
            "{message}"
        );
        assert!(!message.contains("timeout: global"), "{message}");
        assert!(!message.contains("broker summary"), "{message}");
    }

    #[test]
    fn a_passing_nginx_404_is_retried() {
        let (url, requests) = serve(vec![Answer::Status("404 Not Found"), Answer::Page("ok")]);
        assert_eq!(IpotClient::new().fetch_html(&url).unwrap(), "ok");
        assert_eq!(requests.try_iter().count(), 2);
    }

    #[test]
    fn rate_limiting_stops_at_once() {
        let (url, requests) = serve(vec![Answer::Status("429 Too Many Requests")]);
        assert!(matches!(
            IpotClient::new().fetch_html(&url),
            Err(IdxError::RateLimited)
        ));
        assert_eq!(requests.try_iter().count(), 1);
    }
}
