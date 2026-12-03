//! Loans and the payments made on them.

use crate::ids::{AccountId, BankId, LoanId, LoanPaymentId, TxId};
use crate::ownership::OwnerShare;
use crate::{Date, Decimal, Money, Timestamp};

#[derive(Debug, Clone, PartialEq)]
pub struct Loan {
    pub id: LoanId,
    /// Borrowers and their shares of the debt (joint mortgage: several).
    pub owners: Vec<OwnerShare>,
    /// Account the installments are paid from.
    pub linked_account_id: Option<AccountId>,
    pub lender_bank_id: Option<BankId>,
    pub name: String,
    /// Amount borrowed.
    pub principal: Money,
    pub currency: String,
    /// Yearly rate as a fraction: 0.015 = 1.5 %.
    pub annual_rate: Decimal,
    pub start_date: Date,
    pub term_months: u32,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewLoan {
    pub owners: Vec<OwnerShare>,
    pub linked_account_id: Option<AccountId>,
    pub lender_bank_id: Option<BankId>,
    pub name: String,
    pub principal: Money,
    pub currency: String,
    pub annual_rate: Decimal,
    pub start_date: Date,
    pub term_months: u32,
}

/// A payment made on a loan (installment or early repayment).
#[derive(Debug, Clone, PartialEq)]
pub struct LoanPayment {
    pub id: LoanPaymentId,
    pub loan_id: LoanId,
    pub date: Date,
    /// Always positive.
    pub amount: Money,
    /// Matching bank debit, if linked (RUST/16-emprunts.md).
    pub tx_id: Option<TxId>,
    pub note: Option<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewLoanPayment {
    pub loan_id: LoanId,
    pub date: Date,
    pub amount: Money,
    pub tx_id: Option<TxId>,
    pub note: Option<String>,
}
