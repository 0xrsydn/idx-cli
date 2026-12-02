### Bug Fixes

- `ownership import` of a KSEI archive (`.txt` or `.zip`) fails on a row that has no `Code` or a holding larger than its `Sec. Num`, naming the row, where it imported a holding with a blank ticker, an ownership above 100%, or 0% when the share count was too large to compute.
- `ownership import` of a KSEI holder-register PDF with spaced headers (the layout of the last PDF registers, before IDX moved to XLSX) reads the investor classification (`Corporate`, `Individual`, ...) as the investor type, where it left the type empty and stored the classification as the nationality or appended it to the investor's name (`GARIBALDI THOHIR Individual`). Re-import such a release to correct it.
