### Bug Fixes

- Ownership HHI (`ownership ticker`, `ownership concentration`, `get_shareholders`) sums the holders' squared shares before scaling, where it truncated each holder's term and understated concentration by up to a point per holder; GOTO reads 222, not 214. (#105)

### Output Changes

- Ownership `concentration.hhi` is up to one point per holder higher than before for the same release, so HHI-sorted `ownership concentration` results can reorder. (#105)
