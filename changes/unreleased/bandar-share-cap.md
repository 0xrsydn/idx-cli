### Bug Fixes

- `stocks bandar` and `analyze_bandar` no longer report a tier's share of one investor side's buying or selling above 100%: on a rounded summary the top brokers' rounded values can sum past the side's rounded total (BBCA foreign on 2026-10-16, top 10 sellers: 100.10%), and the share is now capped at 100%. (#106)

### Output Changes

- `buy_share_bps` and `sell_share_bps` in `stocks bandar -o json` and `analyze_bandar` tiers are at most `10000`, and a tier's `imbalance_bps` (and the headline `imbalance_bps` and `signal` drawn from it) weighs the capped shares, so it moves toward zero where a share was capped (BBCA foreign, 2026-10-16, top 10: `-189` becomes `-179`); `buy_value`, `sell_value` and `imbalance_value` keep the brokers' own sums, and `method` stays `top_concentration_v1`. (#106)
