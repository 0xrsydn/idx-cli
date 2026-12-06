### Bug Fixes

- After an upgrade, idx no longer serves answers cached by the previous version, offline or as a stale fallback. The older parser could have read the same response differently: shareholder movements cached as `other` before `stock_option` existed, for example. (#108)
