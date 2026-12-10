### Bug Fixes

- `ownership_status` now measures `latest_age_days` from the WIB date, so it no longer reads a day short between 00:00 and 07:00 WIB. (#135)

### Output Changes

- `ownership_status.latest_age_days` can be one day higher than before during the first seven hours of the WIB day, and `newer_release_expected` flips at the same WIB boundary. (#135)
