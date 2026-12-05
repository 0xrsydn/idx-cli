# News Sources

Research on news beyond MSN, measured 2026-10-16 from the maintainer host.

- MSN: strong for large caps (BBCA 10/10 company items), but ADRO, BREN and
  CUAN had no company items even 50 deep, BBRI one. Telkom articles are
  tagged with its NYSE ADR `TLK`, not `TLKM`.
- Google News RSS
  (`news.google.com/rss/search?q=<TICKER>+saham+when:7d&hl=id&gl=ID&ceid=ID:id`):
  plain HTTP, no key. Titles naming the ticker in 7 days: BREN 75/100, GOTO
  75/100, CUAN 54/100, BBRI 37/83, TLKM 17/51, ADRO 14/55; it caught the OJK
  fine on DSSA, BREN and CUAN that MSN missed. Caveats: mixed source
  quality, Google redirect links, feeds offered for personal use, and tickers
  that are words (`CUAN`) need company-name matching. The cheapest upgrade.
- Yahoo search (`v1/finance/search?q=<T>.JK&newsCount=10`): `429` from the
  maintainer host.
- IDX (`www.idx.co.id`, JSON once past Cloudflare):
  - `/primary/ListedCompany/GetAnnouncement?kodeEmiten=ADRO&emitenType=*&indexFrom=0&pageSize=10&dateFrom=19010101&dateTo=20991231&lang=id&keyword=`:
    one issuer's disclosures, newest first (ADRO 188, BREN 177), as
    `{ResultCount, Replies: [{pengumuman: {Kode_Emiten, JudulPengumuman,
    TglPengumuman, ...}, attachments}]}`; `Kode_Emiten` is space-padded.
  - `/primary/NewsAnnouncement/GetNewsSearch?pageNumber=1&pageSize=10&keyword=&lang=id`:
    exchange news (11,390 items) about IDX itself, not companies; the same
    `en-us` items for `lang=id` and `lang=en`.
  - `GetAllAnnouncement` ignores `kodeEmiten` and returns every issuer (78
    on 2026-10-16). Guessed paths answer `503`, not `404`.
  - Every page and API answered the JavaScript challenge with `403` to plain
    curl and `curl_chrome142`, from the maintainer host and a Singapore
    datacenter. The Camofox stealth browser got through by warming a tab on
    the ownership page (~12 s; the disclosure page never passed) and
    navigating that tab to the API; the JSON came only through its
    accessibility snapshot.
