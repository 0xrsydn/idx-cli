use std::collections::BTreeSet;

use serde_json::Value;

use super::auth::{Session, find_token, looks_like_jwt, normalize_token, percent_decode};
use crate::error::IdxError;

pub const ACCESS_COOKIE: &str = "sb_social_access_token";
pub const REFRESH_COOKIE: &str = "sb_social_refresh_token";
pub const STORE_COOKIE: &str = "credentialStorage";
pub const SIGNED_IN_FLAG_COOKIE: &str = "sb_is_social_logged_in";
pub const API_HOST: &str = "exodus.api.stockbit.com";
const ACCESS_SUFFIX: &str = "access_token";
const REFRESH_SUFFIX: &str = "refresh_token";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenPick {
    pub access: Option<usize>,
    pub refresh: Option<usize>,
}

impl TokenPick {
    fn found(&self) -> bool {
        self.access.is_some() || self.refresh.is_some()
    }

    pub fn session(&self, cookies: &[(&str, &str)]) -> Session {
        let value = |at: Option<usize>| at.map(|i| cookies[i].1.to_string()).unwrap_or_default();
        Session {
            access: value(self.access),
            refresh: value(self.refresh),
        }
    }

    pub fn indices(&self) -> impl Iterator<Item = usize> {
        self.access.into_iter().chain(self.refresh)
    }
}

pub fn pick_tokens(cookies: &[(&str, &str)]) -> Option<TokenPick> {
    let jwt_named = |name: &str| {
        cookies
            .iter()
            .position(|(known, value)| *known == name && looks_like_jwt(value))
    };
    let exact = TokenPick {
        access: jwt_named(ACCESS_COOKIE),
        refresh: jwt_named(REFRESH_COOKIE),
    };
    if exact.found() {
        return Some(exact);
    }
    let prefixes: BTreeSet<&str> = cookies
        .iter()
        .filter(|(_, value)| looks_like_jwt(value))
        .filter_map(|(name, _)| name.strip_suffix(REFRESH_SUFFIX))
        .collect();
    let mut prefixes = prefixes.into_iter();
    let (Some(prefix), None) = (prefixes.next(), prefixes.next()) else {
        return None;
    };
    Some(TokenPick {
        access: jwt_named(&format!("{prefix}{ACCESS_SUFFIX}")),
        refresh: jwt_named(&format!("{prefix}{REFRESH_SUFFIX}")),
    })
}

pub fn session_from_store(value: &str) -> Option<Session> {
    let decoded = percent_decode(value.trim());
    [decoded.as_str(), value.trim()]
        .into_iter()
        .filter_map(|candidate| serde_json::from_str::<Value>(candidate).ok())
        .map(|json| Session {
            access: find_token(&json, "access").unwrap_or_default(),
            refresh: find_token(&json, "refresh").unwrap_or_default(),
        })
        .find(|session| !session.is_empty())
}

fn store_json(raw: &str) -> Option<Value> {
    let decoded = percent_decode(raw);
    [decoded.as_str(), raw]
        .into_iter()
        .find_map(|candidate| serde_json::from_str::<Value>(candidate).ok())
}

pub fn parse_paste(raw: &str) -> Result<Session, IdxError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(not_a_session());
    }
    if let Some(json) = store_json(raw) {
        return session_from_store(raw).ok_or_else(|| match json.get("state") {
            Some(_) => store_without_tokens(),
            None => not_a_session(),
        });
    }
    let token = normalize_token(raw);
    if looks_like_jwt(&token) {
        return Ok(Session {
            access: String::new(),
            refresh: token,
        });
    }
    let owned = cookie_pairs(raw);
    let cookies: Vec<(&str, &str)> = owned
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    if let Some(pick) = pick_tokens(&cookies) {
        return Ok(pick.session(&cookies));
    }
    if let Some(store) = cookies.iter().find(|(name, _)| *name == STORE_COOKIE) {
        return session_from_store(store.1).ok_or_else(store_without_tokens);
    }
    Err(match cookies.is_empty() {
        true => not_a_session(),
        false => cookies_without_tokens(),
    })
}

fn not_a_session() -> IdxError {
    IdxError::InvalidInput(format!(
        "not a Stockbit session: paste a request to {API_HOST} copied as cURL (DevTools, \
         Network), its Cookie header, the value of its `{REFRESH_COOKIE}` cookie, or \
         stockbit.com's `{STORE_COOKIE}` cookie"
    ))
}

fn store_without_tokens() -> IdxError {
    IdxError::InvalidInput(format!(
        "that `{STORE_COOKIE}` value holds no tokens: this Stockbit account keeps its session \
         in cookies on {API_HOST}; copy a request to {API_HOST} as cURL (DevTools, Network), \
         or the value of its `{REFRESH_COOKIE}` cookie"
    ))
}

fn cookies_without_tokens() -> IdxError {
    IdxError::InvalidInput(format!(
        "those cookies hold no Stockbit session (`{ACCESS_COOKIE}`, `{REFRESH_COOKIE}`): copy a \
         request to {API_HOST}, not to stockbit.com, as cURL (DevTools, Network)"
    ))
}

fn cookie_pairs(raw: &str) -> Vec<(String, String)> {
    let mut lists = curl_cookies(raw);
    let mut pairs = powershell_cookies(raw);
    if lists.is_empty() && pairs.is_empty() {
        lists = header_cookies(raw);
    }
    if lists.is_empty() && pairs.is_empty() {
        lists.push(raw.to_string());
    }
    pairs.extend(lists.iter().flat_map(|list| parse_cookie_list(list)));
    pairs
}

fn parse_cookie_list(list: &str) -> Vec<(String, String)> {
    list.split([';', '\n'])
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            let name = name.trim();
            let value = value.trim().trim_matches('"');
            let plain = !name.is_empty() && !name.contains(char::is_whitespace);
            plain.then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

fn header_cookies(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|line| cookie_header_value(line.trim()))
        .collect()
}

fn cookie_header_value(header: &str) -> Option<String> {
    let (name, value) = header.split_once(':')?;
    name.trim()
        .eq_ignore_ascii_case("cookie")
        .then(|| value.trim().to_string())
}

fn curl_cookies(raw: &str) -> Vec<String> {
    let command = match raw.contains("^\"") {
        true => uncaret(raw),
        false => raw.to_string(),
    };
    let words = shell_words(&command);
    let is_curl = words.first().is_some_and(|program| {
        let program = program.to_ascii_lowercase();
        let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
        name == "curl" || name == "curl.exe"
    });
    if !is_curl {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut args = words.iter().skip(1);
    while let Some(arg) = args.next() {
        let header = match arg.as_str() {
            "-H" | "--header" => args.next().cloned(),
            "-b" | "--cookie" => {
                found.extend(args.next().cloned());
                continue;
            }
            other => {
                if let Some(cookie) = other
                    .strip_prefix("--cookie=")
                    .or_else(|| other.strip_prefix("-b").filter(|rest| !rest.is_empty()))
                {
                    found.push(cookie.to_string());
                    continue;
                }
                other
                    .strip_prefix("--header=")
                    .or_else(|| other.strip_prefix("-H").filter(|rest| !rest.is_empty()))
                    .map(str::to_string)
            }
        };
        found.extend(header.as_deref().and_then(cookie_header_value));
    }
    found
}

fn uncaret(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (c, c == '^') {
            (_, true) => match chars.next() {
                Some('\r') => {
                    chars.next();
                    out.push(' ');
                }
                Some('\n') => out.push(' '),
                Some(escaped) => out.push(escaped),
                None => {}
            },
            (c, false) => out.push(c),
        }
    }
    out
}

fn shell_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                word.extend(chars.by_ref().take_while(|&c| c != '\''));
            }
            '$' if chars.peek() == Some(&'\'') => {
                chars.next();
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '\'' => break,
                        '\\' => match chars.next() {
                            Some('n') => word.push('\n'),
                            Some('t') => word.push('\t'),
                            Some('r') => word.push('\r'),
                            Some(escaped) => word.push(escaped),
                            None => {}
                        },
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(escaped @ ('"' | '\\' | '$' | '`')) => word.push(escaped),
                            Some('\n') => {}
                            Some(other) => {
                                word.push('\\');
                                word.push(other);
                            }
                            None => word.push('\\'),
                        },
                        c => word.push(c),
                    }
                }
            }
            '\\' | '`' if matches!(chars.peek(), Some('\n' | '\r')) => {
                chars.next_if_eq(&'\r');
                chars.next_if_eq(&'\n');
            }
            '\\' => {
                if let Some(escaped) = chars.next() {
                    in_word = true;
                    word.push(escaped);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

fn powershell_cookies(raw: &str) -> Vec<(String, String)> {
    let lower = raw.to_ascii_lowercase();
    let mut pairs = Vec::new();
    for (at, _) in lower.match_indices("system.net.cookie(") {
        let rest = &raw[at + "system.net.cookie(".len()..];
        let Some((name, rest)) = powershell_string(rest) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(',') else {
            continue;
        };
        if let Some((value, _)) = powershell_string(rest) {
            pairs.push((name, value));
        }
    }
    for (at, _) in lower.match_indices("\"cookie\"") {
        let rest = raw[at + "\"cookie\"".len()..].trim_start();
        if let Some((list, _)) = rest
            .strip_prefix('=')
            .and_then(|rest| powershell_string(rest))
        {
            pairs.extend(parse_cookie_list(&list));
        }
    }
    pairs
}

fn powershell_string(raw: &str) -> Option<(String, &str)> {
    let rest = raw.trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut value = String::new();
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '`' if quote == '"' => {
                if let Some((_, escaped)) = chars.next() {
                    value.push(escaped);
                }
            }
            c if c == quote => {
                if chars.peek().is_some_and(|&(_, next)| next == quote) {
                    chars.next();
                    value.push(quote);
                } else {
                    return Some((value, &rest[at + 1..]));
                }
            }
            c => value.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    use super::*;

    fn jwt(tag: &str) -> String {
        let enc = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        format!(
            "{}.{}.{}",
            enc(r#"{"alg":"none"}"#),
            enc(&format!(r#"{{"exp":1800000000,"tag":"{tag}"}}"#)),
            enc("sig")
        )
    }

    fn pair() -> (String, String) {
        (jwt("access"), jwt("refresh"))
    }

    fn expected() -> Session {
        let (access, refresh) = pair();
        Session { access, refresh }
    }

    fn noisy_cookie_list() -> String {
        let (access, refresh) = pair();
        format!(
            "_ga=GA1.1.123.456; prefs=%7B%22a%22%3A1%7D&x=(y); isLoggedIn=true; player-id=abc-123; \
             x_{REFRESH_COOKIE}={decoy}; {REFRESH_COOKIE}_previous={decoy}; \
             sb_is_social_logged_in=y; {ACCESS_COOKIE}={access}; \
             {REFRESH_COOKIE}={refresh}; amp_x=eyJ0eXAiOi.x",
            decoy = jwt("decoy")
        )
    }

    const COOKIE_ONLY_STORE: &str = r#"{"state":{"user":{"id":1,"username":"demo","country":"ID","watchlist_id":2,"privilege":{"code":"FREE"}}},"version":0}"#;

    fn percent_encode(raw: &str) -> String {
        raw.bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                    (byte as char).to_string()
                }
                other => format!("%{other:02X}"),
            })
            .collect()
    }

    #[test]
    fn test_parse_paste_cookie_only_store_is_not_a_session_and_says_where_to_look() {
        for store in [
            COOKIE_ONLY_STORE.to_string(),
            percent_encode(COOKIE_ONLY_STORE),
        ] {
            let err = parse_paste(&store).unwrap_err();
            assert!(matches!(err, IdxError::InvalidInput(_)), "{err}");
            let message = err.to_string();
            assert!(
                message.contains(API_HOST) && message.contains(REFRESH_COOKIE),
                "{message}"
            );
            assert!(!message.contains("demo"), "never echo the paste: {message}");
        }
        assert!(session_from_store(COOKIE_ONLY_STORE).is_none());
    }

    #[test]
    fn test_parse_paste_store_with_tokens_still_works() {
        let (access, refresh) = pair();
        let store = format!(
            r#"{{"state":{{"access":{{"token":"{access}","expired_at":"x"}},"refresh":{{"token":"{refresh}","expired_at":"y"}},"user":{{"id":1}}}},"version":0}}"#
        );
        assert_eq!(parse_paste(&store).unwrap(), expected());
        assert_eq!(parse_paste(&percent_encode(&store)).unwrap(), expected());
        let in_a_cookie_list = format!("_ga=1; {STORE_COOKIE}={}", percent_encode(&store));
        assert_eq!(parse_paste(&in_a_cookie_list).unwrap(), expected());
    }

    #[test]
    fn test_parse_paste_cookie_header_and_list_take_only_the_token_cookies() {
        let list = noisy_cookie_list();
        assert_eq!(parse_paste(&list).unwrap(), expected());
        for header in [format!("Cookie: {list}"), format!("cookie:{list}")] {
            assert_eq!(parse_paste(&header).unwrap(), expected(), "{header}");
        }
        let request_headers = format!(
            "GET /auth/v1/session HTTP/2\nHost: {API_HOST}\naccept: */*\ncookie: {list}\nuser-agent: x"
        );
        assert_eq!(parse_paste(&request_headers).unwrap(), expected());
    }

    #[test]
    fn test_parse_paste_refresh_cookie_alone_is_a_refresh_session() {
        let (_, refresh) = pair();
        for paste in [refresh.clone(), format!("{REFRESH_COOKIE}={refresh}")] {
            assert_eq!(
                parse_paste(&paste).unwrap(),
                Session {
                    access: String::new(),
                    refresh: refresh.clone()
                }
            );
        }
    }

    #[test]
    fn test_parse_paste_curl_bash_variants() {
        let list = noisy_cookie_list();
        let url = format!("https://{API_HOST}/auth/v1/session");
        let header_form = format!(
            "curl '{url}' \\\n  -H 'accept: application/json' \\\n  -H 'cookie: {list}' \\\n  -H 'origin: https://stockbit.com' \\\n  --compressed"
        );
        let b_form = format!(
            "curl '{url}' \\\n  -H 'accept: application/json' \\\n  -b '{list}' \\\n  -H 'origin: https://stockbit.com'"
        );
        let ansi_form = format!("curl $'{url}' -H $'Cookie: {list}' --compressed");
        let long_form = format!("curl {url} --cookie \"{list}\" --header \"x-a: b\"");
        let inline_form = format!("curl {url} --cookie='{list}'");
        let crlf_form = header_form.replace('\n', "\r\n");
        for command in [
            header_form,
            b_form,
            ansi_form,
            long_form,
            inline_form,
            crlf_form,
        ] {
            assert_eq!(parse_paste(&command).unwrap(), expected(), "{command}");
        }
    }

    #[test]
    fn test_parse_paste_curl_cmd_variant() {
        let list = noisy_cookie_list();
        let caret = |text: &str| -> String {
            text.chars()
                .map(
                    |c| match c.is_ascii_alphanumeric() || " _-:=+~/.,?;()".contains(c) {
                        true => c.to_string(),
                        false => format!("^{c}"),
                    },
                )
                .collect::<String>()
                .replace("^%7", "^%^7")
        };
        assert!(
            caret(&list).contains("^&"),
            "the cmd form escapes with carets"
        );
        let command = format!(
            "curl ^\"https://{API_HOST}/auth/v1/session^\" ^\r\n  -H ^\"accept: */*^\" ^\r\n  -b ^\"{}^\" ^\r\n  -H ^\"origin: https://stockbit.com^\"",
            caret(&list)
        );
        assert_eq!(parse_paste(&command).unwrap(), expected(), "{command}");
        let exe = command.replacen("curl ", "curl.exe ", 1);
        assert_eq!(parse_paste(&exe).unwrap(), expected());
    }

    #[test]
    fn test_parse_paste_powershell_variants() {
        let (access, refresh) = pair();
        let session = format!(
            "$session = New-Object Microsoft.PowerShell.Commands.WebRequestSession\n\
             $session.UserAgent = \"Mozilla/5.0\"\n\
             $session.Cookies.Add((New-Object System.Net.Cookie(\"isLoggedIn\", \"true\", \"/\", \".stockbit.com\")))\n\
             $session.Cookies.Add((New-Object System.Net.Cookie(\"x_{REFRESH_COOKIE}\", \"{decoy}\", \"/\", \".api.stockbit.com\")))\n\
             $session.Cookies.Add((New-Object System.Net.Cookie(\"{ACCESS_COOKIE}\", \"{access}\", \"/\", \".api.stockbit.com\")))\n\
             $session.Cookies.Add((New-Object System.Net.Cookie(\"{REFRESH_COOKIE}\", \"{refresh}\", \"/\", \".api.stockbit.com\")))\n\
             Invoke-WebRequest -UseBasicParsing -Uri \"https://{API_HOST}/auth/v1/session\" `\n\
             -WebSession $session `\n\
             -Headers @{{\n\"accept\"=\"*/*\"\n  \"origin\"=\"https://stockbit.com\"\n}}",
            decoy = jwt("decoy")
        );
        assert_eq!(parse_paste(&session).unwrap(), expected());
        let headers = format!(
            "Invoke-WebRequest -Uri \"https://{API_HOST}/auth/v1/session\" -Headers @{{\n\
             \"accept\"=\"*/*\"\n  \"Cookie\"=\"{}\"\n}}",
            noisy_cookie_list()
        );
        assert_eq!(parse_paste(&headers).unwrap(), expected());
    }

    #[test]
    fn test_parse_paste_cookies_without_tokens_say_so_without_echoing() {
        let cookies = "_ga=GA1.1.secret-ish; isLoggedIn=true; player-id=abc-123";
        for paste in [
            cookies.to_string(),
            format!("curl 'https://stockbit.com/' -b '{cookies}'"),
        ] {
            let message = parse_paste(&paste).unwrap_err().to_string();
            assert!(message.contains(ACCESS_COOKIE), "{message}");
            assert!(!message.contains("secret-ish"), "{message}");
        }
        for paste in ["", "   ", "not a token", "{\"other\":1}"] {
            let message = parse_paste(paste).unwrap_err().to_string();
            assert!(message.contains("not a Stockbit session"), "{message}");
        }
    }

    #[test]
    fn test_pick_tokens_exact_names_win_and_a_lookalike_never_counts() {
        let (access, refresh) = pair();
        let decoy = jwt("decoy");
        let cookies = [
            ("my_sb_social_refresh_token_v0", decoy.as_str()),
            ("sb_social_refresh_tokens", decoy.as_str()),
            ("xsb_social_access_token", decoy.as_str()),
            (REFRESH_COOKIE, refresh.as_str()),
            (ACCESS_COOKIE, access.as_str()),
        ];
        let pick = pick_tokens(&cookies).unwrap();
        assert_eq!(
            pick,
            TokenPick {
                access: Some(4),
                refresh: Some(3)
            }
        );
        assert_eq!(pick.session(&cookies), expected());

        let not_a_jwt = [(REFRESH_COOKIE, "deleted"), (ACCESS_COOKIE, "")];
        assert_eq!(pick_tokens(&not_a_jwt), None);
    }

    #[test]
    fn test_pick_tokens_falls_back_to_one_renamed_pair_only_when_unambiguous() {
        let (access, refresh) = pair();
        let renamed = [
            ("_ga", "GA1.1"),
            ("sb_social_v2_access_token", access.as_str()),
            ("sb_social_v2_refresh_token", refresh.as_str()),
        ];
        assert_eq!(
            pick_tokens(&renamed).map(|pick| pick.session(&renamed)),
            Some(expected()),
            "a renamed pair still signs in"
        );
        let decoy = jwt("decoy");
        let two_accounts = [
            ("sb_social_v2_refresh_token", refresh.as_str()),
            ("sb_securities_refresh_token", decoy.as_str()),
        ];
        assert_eq!(
            pick_tokens(&two_accounts),
            None,
            "two candidate pairs could be the securities session: take neither"
        );
        let access_only = [("sb_social_v2_access_token", access.as_str())];
        assert_eq!(pick_tokens(&access_only), None);
    }

    #[test]
    fn test_shell_words_join_quotes_and_continuations() {
        assert_eq!(
            shell_words("curl 'a'\\''b' \"c\\\"d\" e\\ f \\\n -H $'g\\'h'"),
            ["curl", "a'b", "c\"d", "e f", "-H", "g'h"]
        );
        assert_eq!(shell_words("a `\r\n b"), ["a", "b"]);
        assert_eq!(uncaret("^\"a^&b^\" ^\r\n-c"), "\"a&b\"  -c");
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        fn other_cookie() -> impl Strategy<Value = (String, String)> {
            ("[a-z_]{1,10}", "[A-Za-z0-9.=_-]{0,20}")
        }

        proptest! {
            #[test]
            fn any_paste_is_a_pair_of_jwts_or_a_fixed_error_that_cannot_echo_it(raw in "\\PC{0,300}") {
                match parse_paste(&raw) {
                    Ok(session) => {
                        prop_assert!(!session.is_empty());
                        for token in [&session.access, &session.refresh] {
                            prop_assert!(token.is_empty() || looks_like_jwt(token), "{token}");
                        }
                    }
                    Err(err) => {
                        let fixed = [not_a_session(), store_without_tokens(), cookies_without_tokens()]
                            .map(|known| known.to_string());
                        prop_assert!(fixed.contains(&err.to_string()), "{err}");
                    }
                }
            }

            #[test]
            fn the_token_cookies_are_found_among_any_other_cookies_in_any_order(
                others in proptest::collection::vec(other_cookie(), 0..8),
                at in 0..9usize,
                with_access in any::<bool>(),
                form in 0..4usize,
            ) {
                let (access, refresh) = pair();
                let mut cookies: Vec<(String, String)> = others
                    .into_iter()
                    .filter(|(name, _)| !name.ends_with(REFRESH_SUFFIX) && !name.ends_with(ACCESS_SUFFIX))
                    .collect();
                let at = at.min(cookies.len());
                cookies.insert(at, (REFRESH_COOKIE.to_string(), refresh.clone()));
                if with_access {
                    cookies.push((ACCESS_COOKIE.to_string(), access.clone()));
                }
                let list = cookies
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("; ");
                let paste = match form {
                    0 => list,
                    1 => format!("Cookie: {list}"),
                    2 => format!("curl 'https://{API_HOST}/' \\\n  -b '{list}'"),
                    _ => format!("curl \"https://{API_HOST}/\" -H \"cookie: {list}\""),
                };
                let session = parse_paste(&paste).unwrap();
                prop_assert_eq!(session.refresh, refresh);
                prop_assert_eq!(session.access, if with_access { access } else { String::new() });
            }
        }
    }
}
