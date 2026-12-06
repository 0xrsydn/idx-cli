### Bug Fixes

- Every HTTP request now has an overall timeout. Ownership report downloads from non-IDX hosts (`ownership import --fetch`, investor PDF/XLSX) had none and could hang forever; they now give up after 10 minutes. Bing discovery requests give up after 30 seconds. (#108)

### Notes

- Lints now forbid building an HTTP agent outside `idx-core`'s `http` module and `unwrap()` outside tests. (#108)
