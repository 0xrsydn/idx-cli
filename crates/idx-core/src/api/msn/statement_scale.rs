use crate::api::types::{StatementKind, StatementUnit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MsnScale {
    AsSent,
    Millions,
    MillionfoldInflated,
    Mislabeled,
}

const MSN_MILLION: f64 = 1_000_000.0;

impl MsnScale {
    fn normalize(self, value: f64) -> Option<f64> {
        match self {
            Self::AsSent => Some(value),
            Self::Millions => Some((value * MSN_MILLION).round()),
            Self::MillionfoldInflated => Some(value / MSN_MILLION),
            Self::Mislabeled => None,
        }
    }
}

type MsnField = (MsnScale, StatementUnit);

fn declared_field(statement: StatementKind, field: &str) -> Option<MsnField> {
    match statement {
        StatementKind::BalanceSheet => balance_sheet_field(field),
        StatementKind::CashFlow => cash_flow_field(field),
        StatementKind::Income => income_statement_field(field),
    }
}

pub(super) fn normalize_statement_value(
    statement: StatementKind,
    field: &str,
    value: f64,
) -> Option<f64> {
    let (scale, _) = declared_field(statement, field)?;
    scale.normalize(value)
}

impl StatementKind {
    pub fn unit_of(self, field: &str) -> Option<StatementUnit> {
        declared_field(self, field)
            .filter(|(scale, _)| *scale != MsnScale::Mislabeled)
            .map(|(_, unit)| unit)
    }
}

fn balance_sheet_field(field: &str) -> Option<MsnField> {
    Some(match field {
        "accountsReceivableTradeGross"
        | "deferredIncomeTaxCurrentAsset"
        | "inventoriesOther"
        | "provisionForDoubtfulAccounts"
        | "receivablesOther" => (MsnScale::Millions, StatementUnit::CurrencyAmount),
        "tangibleBookValuePerShareCommonEq" => (
            MsnScale::MillionfoldInflated,
            StatementUnit::CurrencyPerShare,
        ),
        "fullTimeEmployees" | "numberOfCommonShareholders" => {
            (MsnScale::MillionfoldInflated, StatementUnit::Count)
        }
        "accountsPayable"
        | "accountsReceivableTradeNet"
        | "accruedExpenses"
        | "accumulatedDepreciationTotal"
        | "accumulatedIntangibleAmortSuppl"
        | "accumulatedIntangibleAmortization"
        | "additionalPaidInCapital"
        | "buildingsGross"
        | "capitalLeaseObligations"
        | "cash"
        | "cashAndShortTermInvestments"
        | "cashEquivalents"
        | "commonStock"
        | "commonStockTotal"
        | "currDerivativeLiabHedgingSuppl"
        | "currentPortOfLTDebtCapitalLeases"
        | "customerAdvances"
        | "deferredIncomeTax"
        | "deferredIncomeTaxLTLiability"
        | "deferredRevenueCurrent"
        | "deferredRevenueLongTerm"
        | "dividendsPayable"
        | "goodwillNet"
        | "incomeTaxesPayable"
        | "intangibles"
        | "intangiblesGross"
        | "intangiblesNet"
        | "inventoriesFinishedGoods"
        | "inventoriesRawMaterials"
        | "inventoriesWorkInProgress"
        | "landImprovementsGross"
        | "leasesGross"
        | "longTermDebt"
        | "longTermDebtMaturingIn2Or3Years"
        | "longTermDebtMaturingIn4Or5Years"
        | "longTermDebtMaturingInYear2"
        | "longTermDebtMaturingInYear3"
        | "longTermDebtMaturingInYear4"
        | "longTermDebtMaturingInYear5"
        | "longTermDebtMaturingInYear6AndBeyond"
        | "longTermDebtMaturingWithin1Year"
        | "longTermInvestments"
        | "ltInvestmentAffiliateCompanies"
        | "machineryEquipmentGross"
        | "minorityInterest"
        | "netDebtInclPrefStockMinInterest"
        | "noteReceivableLongTerm"
        | "notesPayableShortTermDebt"
        | "notesReceivableShortTerm"
        | "operatingLeasePaymentsDueInYear1"
        | "operatingLeasePaymentsDueInYear2"
        | "operatingLeasePaymentsDueInYear3"
        | "operatingLeasePaymentsDueInYear4"
        | "operatingLeasePaymentsDueInYear5"
        | "operatingLeasePaymentsDueInYear6AndBeyond"
        | "operatingLeasePymtsDuein2Or3Years"
        | "operatingLeasePymtsDuein45Years"
        | "otherAssetsTotal"
        | "otherBearingLiabilitiesTotal"
        | "otherComprehensiveIncome"
        | "otherCurrentAssets"
        | "otherCurrentAssetsTotal"
        | "otherCurrentLiabilities"
        | "otherCurrentLiabilitiesTotal"
        | "otherEquityTotal"
        | "otherLiabilitiesTotal"
        | "otherLongTermAssets"
        | "otherLongTermAssetsTotal"
        | "otherLongTermLiabilities"
        | "otherPayables"
        | "otherPropertyPlantEquipmentGross"
        | "payableAccrued"
        | "prepaidExpenses"
        | "propertyPlantEquipmentTotalGross"
        | "propertyPlantEquipmentTotalNet"
        | "retainedEarningsAccumulatedDeficit"
        | "shortTermInvestments"
        | "tangibleBookValueCommonEquity"
        | "totalAssets"
        | "totalCurrentAssets"
        | "totalCurrentAssetsLessInventory"
        | "totalCurrentLiabilities"
        | "totalDebt"
        | "totalDeposits"
        | "totalEquity"
        | "totalEquityMinorityInterest"
        | "totalInventory"
        | "totalInvestmentSecurities"
        | "totalLiabilities"
        | "totalLiabilitiesShareholdersEquity"
        | "totalLongTermDebt"
        | "totalLongTermDebtSupplemental"
        | "totalOperatingLeasesSupplemental"
        | "totalReceivablesNet"
        | "totalShortTermBorrowings"
        | "translationAdjustment"
        | "unrealizedGainLoss" => (MsnScale::AsSent, StatementUnit::CurrencyAmount),
        "sharesOutstandingCommonStockPrimaryIssue"
        | "totalCommonSharesOutstanding"
        | "treasurySharesCommonStockPrimaryIssue" => (MsnScale::AsSent, StatementUnit::Count),
        "currentRatio" | "longTermDebtToEquity" | "quickRatio" => {
            (MsnScale::AsSent, StatementUnit::Ratio)
        }
        _ => return None,
    })
}

fn cash_flow_field(field: &str) -> Option<MsnField> {
    Some(match field {
        "accountsPayable"
        | "accountsReceivable"
        | "acquisitionofBusiness"
        | "capitalExpenditures"
        | "cashDividendsPaidCommon"
        | "cashFromFinancingActivities"
        | "cashFromInvestingActivities"
        | "cashFromOperatingActivities"
        | "cashInterestPaidSupplemental"
        | "cashTaxesPaidSupplemental"
        | "changesInWorkingCapital"
        | "commonStockNet"
        | "depreciationDepletion"
        | "depreciationSupplemental"
        | "financingCashFlowItems"
        | "foreignExchangeEffects"
        | "inventories"
        | "investmentNet"
        | "issuanceRetirementOfDebtNet"
        | "issuanceRetirementOfStockNet"
        | "longTermDebtIssued"
        | "longTermDebtNet"
        | "longTermDebtReduction"
        | "netCashBeginningBalance"
        | "netCashEndingBalance"
        | "netChangeInCash"
        | "netIncomeStartingLine"
        | "nonCashItems"
        | "otherAssets"
        | "otherAssetsLiabilitiesNet"
        | "otherFinancingCashFlow"
        | "otherInvestingCashFlow"
        | "otherInvestingCashFlowItemsTotal"
        | "otherLiabilities"
        | "otherNonCashItems"
        | "purchaseOfFixedAssets"
        | "purchaseOfInvestments"
        | "repurchaseRetirementOfCommon"
        | "saleIssuanceOfCommon"
        | "saleMaturityOfInvestment"
        | "saleOfFixedAssets"
        | "shortTermDebtIssued"
        | "shortTermDebtNet"
        | "shortTermDebtReduction"
        | "totalCashDividendsPaid"
        | "totalDebtIssued"
        | "totalDebtReduction" => (MsnScale::AsSent, StatementUnit::CurrencyAmount),
        _ => return None,
    })
}

fn income_statement_field(field: &str) -> Option<MsnField> {
    Some(match field {
        "advertisingExpense"
        | "advertisingExpenseSupplemental"
        | "allOtherFees"
        | "amortizationOfIntangiblesSupplemental"
        | "auditFees"
        | "auditRelatedFees"
        | "currentTaxDomestic"
        | "currentTaxForeign"
        | "currentTaxLocal"
        | "currentTaxTotal"
        | "deferredTaxDomestic"
        | "discontinuedOperations"
        | "impairmentAssetsHeldForSale"
        | "incomeInclExtraBeforeDistributions"
        | "incomeTaxExImpactOfSpeciaItems"
        | "incomeTaxTotal"
        | "interestExpenseNonOperating"
        | "interestExpenseSupplemental"
        | "laborRelatedExpenses"
        | "netIncomeAfterTaxes"
        | "netInterestIncome"
        | "netPremiumsEarned"
        | "netSales"
        | "nonRecurringItemsTotal"
        | "normalizedEBIT"
        | "normalizedIncomeAfterTaxes"
        | "normalizedIncomeBeforeTaxes"
        | "otherExpense"
        | "otherNonOperatingIncomeExpense"
        | "otherUnusualExpense"
        | "otherUnusualExpenseIncome"
        | "otherUnusualIncome"
        | "rentalExpenseSupplemental"
        | "researchDevelopmentExpSupplemental"
        | "stockBasedCompensationSupplemental"
        | "taxFees"
        | "totalInterestExpense" => (MsnScale::Millions, StatementUnit::CurrencyAmount),
        "minorityInterest" => (MsnScale::Mislabeled, StatementUnit::CurrencyPerShare),
        "bankTotalRevenue"
        | "costOfRevenue"
        | "costOfRevenueTotal"
        | "depreciationSupplemental"
        | "effectOfSpecialItemsOnIncomeTaxes"
        | "financing"
        | "grossProfit"
        | "impairmentAssetsHeldForUse"
        | "incomeAvailableToComExclExtraOrd"
        | "incomeAvailableToComInclExtraOrd"
        | "interestExpenseNetNonOperating"
        | "interestIncExpNetNonOpTotal"
        | "interestInvestIncomeNonOperating"
        | "investing"
        | "investmentIncomeNonOperating"
        | "investmentIncomeOperating"
        | "investmentSecuritiesGains"
        | "laborRelatedExpense"
        | "loanLossProvision"
        | "lossesBenefitsAndAdjustmentsTotal"
        | "netIncomeBeforeExtraItems"
        | "netIncomeBeforeTaxes"
        | "normalizedEBITDA"
        | "normalizedIncAvailToCom"
        | "operatingIncome"
        | "otherNet"
        | "provisionForIncomeTaxes"
        | "researchDevelopment"
        | "sellingGeneralAdminExpenses"
        | "sellingGeneralAdminExpensesTotal"
        | "total"
        | "totalOperatingExpense"
        | "totalRevenue"
        | "unusualExpenseIncome" => (MsnScale::AsSent, StatementUnit::CurrencyAmount),
        "basicEPSExcludingExtraordinaryItems"
        | "basicEPSIncludingExtraordinaryItems"
        | "basicNormalizedEPS"
        | "dilutedEPSExcludingExtraOrdItems"
        | "dilutedEPSIncludingExtraOrdItems"
        | "dilutedNormalizedEPS"
        | "dpsCommonStockPrimaryIssue" => (MsnScale::AsSent, StatementUnit::CurrencyPerShare),
        "basicWeightedAverageShares" | "dilutedWeightedAverageShares" => {
            (MsnScale::AsSent, StatementUnit::Count)
        }
        "effectiveTaxRate" | "grossMargin" | "netMargin" | "operatingMargin" => {
            (MsnScale::AsSent, StatementUnit::Percent)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::map::parse_financial_statements;
    use super::super::raw_types::RawFinancialStatement;
    use super::normalize_statement_value;
    use crate::api::types::{FinancialStatements, StatementKind, StatementSection, StatementUnit};

    const BBCA_BANK: &str = include_str!("../../../tests/fixtures/msn_financials_bbca.json");
    const TLKM_INDUSTRY: &str = include_str!("../../../tests/fixtures/msn_financials_tlkm.json");

    fn parsed(symbol: &str, fixture: &str) -> FinancialStatements {
        let raw: Vec<RawFinancialStatement> =
            serde_json::from_str(fixture).expect("fixture should deserialize");
        parse_financial_statements(symbol, &raw).expect("fixture should parse")
    }

    fn value(section: &Option<StatementSection>, field: &str) -> f64 {
        *section
            .as_ref()
            .expect("fixture has this statement")
            .values
            .get(field)
            .unwrap_or_else(|| panic!("{field} should survive normalization"))
    }

    fn assert_same_order_of_magnitude(left: (&str, f64), right: (&str, f64)) {
        let ratio = (left.1 / right.1).abs();
        assert!(
            (0.1..=10.0).contains(&ratio),
            "{} ({}) and {} ({}) should share an order of magnitude once both are absolute currency",
            left.0,
            left.1,
            right.0,
            right.1
        );
    }

    fn assert_close(field: &str, actual: f64, expected: f64, tolerance: f64) {
        assert!(
            ((actual - expected) / expected).abs() <= tolerance,
            "{field} should be {expected} within {tolerance}, got {actual}"
        );
    }

    fn raw_field_count(fixture: &str, section: &str) -> usize {
        let raw: serde_json::Value = serde_json::from_str(fixture).expect("fixture is JSON");
        raw[0][section]
            .as_object()
            .expect("fixture has the section")
            .values()
            .filter_map(serde_json::Value::as_object)
            .map(|group| group.values().filter(|value| value.is_number()).count())
            .sum()
    }

    #[test]
    fn test_normalize_statement_value_bank_income_is_absolute_currency() {
        let income = parsed("BBCA.JK", BBCA_BANK).income_statement;
        let field = |name| (name, value(&income, name));

        assert_same_order_of_magnitude(
            field("netIncomeBeforeTaxes"),
            field("incomeAvailableToComExclExtraOrd"),
        );
        assert_same_order_of_magnitude(
            field("normalizedIncomeBeforeTaxes"),
            field("netIncomeBeforeTaxes"),
        );
        assert_same_order_of_magnitude(field("netInterestIncome"), field("bankTotalRevenue"));
        assert_eq!(
            value(&income, "netInterestIncome"),
            21_108_433_000_000.0,
            "MSN sends netInterestIncome in millions of IDR"
        );
        assert_eq!(
            value(&income, "totalInterestExpense"),
            3_483_815_000_000.0,
            "MSN sends totalInterestExpense in millions of IDR"
        );
        assert_eq!(
            value(&income, "incomeInclExtraBeforeDistributions"),
            value(&income, "incomeAvailableToComInclExtraOrd"),
            "net income reported in millions matches the absolute copy MSN sends beside it"
        );
        assert_eq!(
            value(&income, "incomeTaxTotal"),
            value(&income, "provisionForIncomeTaxes"),
            "income tax reported in millions matches the absolute provision"
        );
        assert_eq!(
            value(&income, "netIncomeAfterTaxes"),
            14_689_799_000_000.0,
            "MSN sends netIncomeAfterTaxes in millions of IDR"
        );
        assert_eq!(
            value(&income, "netIncomeBeforeTaxes"),
            18_077_072_000_000.0,
            "fields MSN already sends in IDR pass through"
        );
    }

    #[test]
    fn test_normalize_statement_value_counts_and_per_share_values_lose_the_spurious_million() {
        let balance = parsed("BBCA.JK", BBCA_BANK).balance_sheet;

        let employees = value(&balance, "fullTimeEmployees");
        assert_eq!(employees, 27_682.0, "BBCA reports 27,682 employees");
        assert!(
            employees < 1_000_000.0,
            "a headcount of {employees} means the millionfold inflation survived"
        );

        let shares = value(&balance, "totalCommonSharesOutstanding");
        assert_eq!(
            shares, 122_876_240_600.0,
            "share counts are already plain counts"
        );
        let book_per_share = value(&balance, "tangibleBookValuePerShareCommonEq");
        assert_close(
            "tangibleBookValuePerShareCommonEq",
            book_per_share,
            2_094.762_2,
            1e-9,
        );
        assert_close(
            "tangibleBookValuePerShareCommonEq",
            book_per_share,
            value(&balance, "tangibleBookValueCommonEquity") / shares,
            0.01,
        );
        assert_eq!(
            value(&balance, "minorityInterest"),
            226_386_000_000.0,
            "the balance sheet's minorityInterest is a real IDR amount"
        );
    }

    #[test]
    fn test_normalize_statement_value_drops_income_minority_interest_that_repeats_eps() {
        let income = parsed("BBCA.JK", BBCA_BANK).income_statement;
        let values = &income
            .as_ref()
            .expect("fixture has an income statement")
            .values;

        assert!(
            !values.contains_key("minorityInterest"),
            "MSN fills the income statement's minorityInterest with diluted EPS (116.7848), not an amount"
        );
        assert_eq!(
            value(&income, "basicEPSExcludingExtraordinaryItems"),
            119.4873,
            "EPS is IDR per share as sent"
        );
        assert_eq!(
            value(&income, "netMargin"),
            59.7104,
            "margins are percentages as sent"
        );
    }

    #[test]
    fn test_normalize_statement_value_industry_statements_reconcile() {
        let statements = parsed("TLKM.JK", TLKM_INDUSTRY);
        let income = statements.income_statement;
        let balance = statements.balance_sheet;
        let field = |name| (name, value(&income, name));

        assert_eq!(
            value(&income, "netSales"),
            value(&income, "totalRevenue"),
            "netSales in millions matches totalRevenue in IDR"
        );
        assert_same_order_of_magnitude(
            field("netIncomeBeforeTaxes"),
            field("incomeAvailableToComExclExtraOrd"),
        );
        assert_same_order_of_magnitude(field("normalizedEBIT"), field("operatingIncome"));
        assert_same_order_of_magnitude(
            field("netIncomeAfterTaxes"),
            field("netIncomeBeforeExtraItems"),
        );
        assert_eq!(
            value(&income, "netInterestIncome"),
            -value(&income, "interestIncExpNetNonOpTotal"),
            "net interest in millions mirrors the absolute non-operating interest line"
        );

        assert_eq!(
            value(&balance, "accountsReceivableTradeGross")
                + value(&balance, "provisionForDoubtfulAccounts"),
            value(&balance, "accountsReceivableTradeNet"),
            "gross receivables less the doubtful-account provision is net receivables"
        );
        assert_eq!(
            value(&balance, "accountsReceivableTradeNet") + value(&balance, "receivablesOther"),
            value(&balance, "totalReceivablesNet"),
            "trade and other receivables add up to total receivables"
        );
        assert_eq!(
            value(&balance, "inventoriesFinishedGoods") + value(&balance, "inventoriesOther"),
            value(&balance, "totalInventory"),
            "inventory components add up to total inventory"
        );
        assert_eq!(value(&balance, "fullTimeEmployees"), 18_539.0);
        assert_close(
            "tangibleBookValuePerShareCommonEq",
            value(&balance, "tangibleBookValuePerShareCommonEq"),
            value(&balance, "tangibleBookValueCommonEquity")
                / value(&balance, "totalCommonSharesOutstanding"),
            0.01,
        );
    }

    #[test]
    fn test_normalize_statement_value_keeps_every_field_msn_sends() {
        for (symbol, fixture) in [("BBCA.JK", BBCA_BANK), ("TLKM.JK", TLKM_INDUSTRY)] {
            let statements = parsed(symbol, fixture);
            for (section, parsed, mislabeled) in [
                ("balanceSheets", &statements.balance_sheet, 0),
                ("cashFlow", &statements.cash_flow, 0),
                ("incomeStatement", &statements.income_statement, 1),
            ] {
                let kept = parsed.as_ref().map_or(0, |section| section.values.len());
                assert_eq!(
                    kept + mislabeled,
                    raw_field_count(fixture, section),
                    "{symbol} {section}: a field MSN sends has no declared scale"
                );
            }
        }
    }

    #[test]
    fn test_normalize_statement_value_drops_fields_without_a_declared_scale() {
        for statement in [
            StatementKind::BalanceSheet,
            StatementKind::CashFlow,
            StatementKind::Income,
        ] {
            assert_eq!(
                normalize_statement_value(statement, "fiscalYearEndMonth", 3.0),
                None,
                "{statement:?}: an undeclared field could be in either scale, so it is withheld"
            );
        }
        assert_eq!(
            normalize_statement_value(StatementKind::Income, "minorityInterest", 116.7848),
            None
        );
        assert_eq!(
            normalize_statement_value(StatementKind::BalanceSheet, "minorityInterest", 1.0),
            Some(1.0)
        );
    }

    fn kept_sections(statements: &FinancialStatements) -> Vec<(StatementKind, &StatementSection)> {
        [
            (StatementKind::BalanceSheet, &statements.balance_sheet),
            (StatementKind::CashFlow, &statements.cash_flow),
            (StatementKind::Income, &statements.income_statement),
        ]
        .into_iter()
        .filter_map(|(kind, section)| Some((kind, section.as_ref()?)))
        .collect()
    }

    #[test]
    fn test_unit_of_covers_every_field_a_statement_keeps() {
        for (symbol, fixture) in [("BBCA.JK", BBCA_BANK), ("TLKM.JK", TLKM_INDUSTRY)] {
            let statements = parsed(symbol, fixture);
            for (kind, section) in kept_sections(&statements) {
                for field in section.values.keys() {
                    assert!(
                        kind.unit_of(field).is_some(),
                        "{symbol} {kind:?}: {field} survives normalization but has no unit"
                    );
                }
            }
        }
    }

    #[test]
    fn test_unit_of_classifies_each_kind_of_field() {
        for (kind, field, unit) in [
            (
                StatementKind::Income,
                "totalRevenue",
                StatementUnit::CurrencyAmount,
            ),
            (
                StatementKind::Income,
                "netInterestIncome",
                StatementUnit::CurrencyAmount,
            ),
            (
                StatementKind::CashFlow,
                "capitalExpenditures",
                StatementUnit::CurrencyAmount,
            ),
            (
                StatementKind::BalanceSheet,
                "minorityInterest",
                StatementUnit::CurrencyAmount,
            ),
            (
                StatementKind::Income,
                "basicEPSExcludingExtraordinaryItems",
                StatementUnit::CurrencyPerShare,
            ),
            (
                StatementKind::Income,
                "dpsCommonStockPrimaryIssue",
                StatementUnit::CurrencyPerShare,
            ),
            (
                StatementKind::BalanceSheet,
                "tangibleBookValuePerShareCommonEq",
                StatementUnit::CurrencyPerShare,
            ),
            (
                StatementKind::BalanceSheet,
                "fullTimeEmployees",
                StatementUnit::Count,
            ),
            (
                StatementKind::BalanceSheet,
                "numberOfCommonShareholders",
                StatementUnit::Count,
            ),
            (
                StatementKind::BalanceSheet,
                "totalCommonSharesOutstanding",
                StatementUnit::Count,
            ),
            (
                StatementKind::Income,
                "dilutedWeightedAverageShares",
                StatementUnit::Count,
            ),
            (StatementKind::Income, "netMargin", StatementUnit::Percent),
            (
                StatementKind::Income,
                "effectiveTaxRate",
                StatementUnit::Percent,
            ),
            (
                StatementKind::BalanceSheet,
                "currentRatio",
                StatementUnit::Ratio,
            ),
            (
                StatementKind::BalanceSheet,
                "longTermDebtToEquity",
                StatementUnit::Ratio,
            ),
        ] {
            assert_eq!(kind.unit_of(field), Some(unit), "{kind:?} {field}");
        }
    }

    #[test]
    fn test_unit_of_withholds_fields_a_statement_never_keeps() {
        assert_eq!(
            StatementKind::Income.unit_of("minorityInterest"),
            None,
            "the income statement's minorityInterest is withheld, so it has no unit to render"
        );
        for kind in [
            StatementKind::BalanceSheet,
            StatementKind::CashFlow,
            StatementKind::Income,
        ] {
            assert_eq!(kind.unit_of("fiscalYearEndMonth"), None, "{kind:?}");
        }
    }

    #[test]
    fn test_unit_of_agrees_with_the_values_msn_sends() {
        for (symbol, fixture) in [("BBCA.JK", BBCA_BANK), ("TLKM.JK", TLKM_INDUSTRY)] {
            let statements = parsed(symbol, fixture);
            for (kind, section) in kept_sections(&statements) {
                for (field, value) in &section.values {
                    let unit = kind.unit_of(field).expect("every kept field has a unit");
                    let plausible = match unit {
                        StatementUnit::Count => value.fract() == 0.0 && *value >= 0.0,
                        StatementUnit::Percent => value.abs() <= 100.0,
                        StatementUnit::Ratio => value.abs() < 100.0,
                        StatementUnit::CurrencyPerShare => value.abs() < 1_000_000.0,
                        StatementUnit::CurrencyAmount => true,
                    };
                    assert!(
                        plausible,
                        "{symbol} {kind:?}: {field} = {value} cannot be a {unit:?}"
                    );
                }
            }

            let income = &statements.income_statement;
            assert_close(
                "basicEPSExcludingExtraordinaryItems",
                value(income, "basicEPSExcludingExtraordinaryItems"),
                value(income, "incomeAvailableToComExclExtraOrd")
                    / value(income, "basicWeightedAverageShares"),
                0.01,
            );
        }
    }
}
