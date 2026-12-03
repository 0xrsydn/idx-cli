#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Statement {
    BalanceSheet,
    CashFlow,
    Income,
}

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

pub(super) fn normalize_statement_value(
    statement: Statement,
    field: &str,
    value: f64,
) -> Option<f64> {
    let scale = match statement {
        Statement::BalanceSheet => balance_sheet_field(field),
        Statement::CashFlow => cash_flow_field(field),
        Statement::Income => income_statement_field(field),
    }?;
    scale.normalize(value)
}

fn balance_sheet_field(field: &str) -> Option<MsnScale> {
    Some(match field {
        "accountsReceivableTradeGross"
        | "deferredIncomeTaxCurrentAsset"
        | "inventoriesOther"
        | "provisionForDoubtfulAccounts"
        | "receivablesOther" => MsnScale::Millions,
        "fullTimeEmployees"
        | "numberOfCommonShareholders"
        | "tangibleBookValuePerShareCommonEq" => MsnScale::MillionfoldInflated,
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
        | "currentRatio"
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
        | "longTermDebtToEquity"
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
        | "quickRatio"
        | "retainedEarningsAccumulatedDeficit"
        | "sharesOutstandingCommonStockPrimaryIssue"
        | "shortTermInvestments"
        | "tangibleBookValueCommonEquity"
        | "totalAssets"
        | "totalCommonSharesOutstanding"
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
        | "treasurySharesCommonStockPrimaryIssue"
        | "unrealizedGainLoss" => MsnScale::AsSent,
        _ => return None,
    })
}

fn cash_flow_field(field: &str) -> Option<MsnScale> {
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
        | "totalDebtReduction" => MsnScale::AsSent,
        _ => return None,
    })
}

fn income_statement_field(field: &str) -> Option<MsnScale> {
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
        | "totalInterestExpense" => MsnScale::Millions,
        "minorityInterest" => MsnScale::Mislabeled,
        "bankTotalRevenue"
        | "basicEPSExcludingExtraordinaryItems"
        | "basicEPSIncludingExtraordinaryItems"
        | "basicNormalizedEPS"
        | "basicWeightedAverageShares"
        | "costOfRevenue"
        | "costOfRevenueTotal"
        | "depreciationSupplemental"
        | "dilutedEPSExcludingExtraOrdItems"
        | "dilutedEPSIncludingExtraOrdItems"
        | "dilutedNormalizedEPS"
        | "dilutedWeightedAverageShares"
        | "dpsCommonStockPrimaryIssue"
        | "effectOfSpecialItemsOnIncomeTaxes"
        | "effectiveTaxRate"
        | "financing"
        | "grossMargin"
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
        | "netMargin"
        | "normalizedEBITDA"
        | "normalizedIncAvailToCom"
        | "operatingIncome"
        | "operatingMargin"
        | "otherNet"
        | "provisionForIncomeTaxes"
        | "researchDevelopment"
        | "sellingGeneralAdminExpenses"
        | "sellingGeneralAdminExpensesTotal"
        | "total"
        | "totalOperatingExpense"
        | "totalRevenue"
        | "unusualExpenseIncome" => MsnScale::AsSent,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::map::parse_financial_statements;
    use super::super::raw_types::RawFinancialStatement;
    use super::{Statement, normalize_statement_value};
    use crate::api::types::{FinancialStatements, StatementSection};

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
            Statement::BalanceSheet,
            Statement::CashFlow,
            Statement::Income,
        ] {
            assert_eq!(
                normalize_statement_value(statement, "fiscalYearEndMonth", 3.0),
                None,
                "{statement:?}: an undeclared field could be in either scale, so it is withheld"
            );
        }
        assert_eq!(
            normalize_statement_value(Statement::Income, "minorityInterest", 116.7848),
            None
        );
        assert_eq!(
            normalize_statement_value(Statement::BalanceSheet, "minorityInterest", 1.0),
            Some(1.0)
        );
    }
}
