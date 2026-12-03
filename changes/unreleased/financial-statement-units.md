### Bug Fixes

- `stocks financials` and the MCP `get_company` financials section no longer mix scales inside one statement: amounts MSN sends in millions (such as `netInterestIncome`, `netSales` and `incomeTaxTotal`) are now whole currency units like the rest, and statements cached by an earlier version are fetched again rather than served, even with `--offline`. (#101)
- `fullTimeEmployees` and `numberOfCommonShareholders` are plain counts and `tangibleBookValuePerShareCommonEq` is currency per share, instead of a million times too large. (#101)

- `stocks financials` and the MCP `get_company` financials section show the most recent period MSN has, such as 2026 Q3, instead of the first one it lists, which was often two quarters old; when a fourth quarter and a full year end the same day, the quarter is shown. (#101)

### Output Changes

- **Breaking:** in financial statement `values`, the fields MSN sends in millions (`netInterestIncome`, `totalInterestExpense`, `netIncomeAfterTaxes`, `normalizedIncomeBeforeTaxes`, `normalizedIncomeAfterTaxes`, `normalizedEBIT`, `netSales`, `netPremiumsEarned`, `incomeInclExtraBeforeDistributions`, `incomeTaxTotal`, `currentTaxTotal`, receivable and inventory sub-lines, and the other income statement supplementals) are a million times larger, and `fullTimeEmployees`, `numberOfCommonShareholders` and `tangibleBookValuePerShareCommonEq` are a million times smaller. (#101)
- **Breaking:** the income statement no longer carries `minorityInterest`, which MSN fills with diluted EPS; the balance sheet's `minorityInterest` is unchanged, and fields MSN adds later are withheld until their scale is declared. (#101)
