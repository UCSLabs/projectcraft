//! What a resource says about itself besides its rates and calendar: contact details, notes and
//! marks, as Microsoft Project's Resource Information. None of it moves a date or a cost.

use serde::{Deserialize, Serialize};

use crate::resource::clean;
use crate::{Details, Hyperlink, ModelError, is_false};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceDetails {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub email: String,
    /// The account a work resource signs in with at work: text, never used to sign in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub logon: String,
    /// Any code the owner uses: a cost centre, a payroll number.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// Booked as Proposed; else Committed.
    #[serde(skip_serializing_if = "is_false")]
    pub proposed: bool,
    /// A role (Joiner), not a person.
    #[serde(skip_serializing_if = "is_false")]
    pub generic: bool,
    /// Keeps its assignments and can't be given new ones.
    #[serde(skip_serializing_if = "is_false")]
    pub inactive: bool,
    /// A budget resource: it is on no task, only on the project as a whole, with one amount.
    #[serde(skip_serializing_if = "is_false")]
    pub budget: bool,
    /// The project's budget for it: working minutes, hundredths of a material's label, or minor
    /// units of a cost. 0 unless it is a budget resource.
    #[serde(skip_serializing_if = "is_nothing")]
    pub budget_amount: i64,
    /// The days that budget was typed on, when it was typed by day ([`crate::Project::set_day_budget`]);
    /// they add up to it, or don't count.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub budget_days: std::collections::BTreeMap<crate::Date, i64>,
    /// That budget as each baseline (0 to 10) saved it.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub budget_baselines: std::collections::BTreeMap<u8, BudgetBaseline>,
    /// Leveling leaves its work where it is.
    #[serde(skip_serializing_if = "is_false")]
    pub no_leveling: bool,
    /// Plain text; lines end in `\n`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "Hyperlink::is_empty")]
    pub hyperlink: Hyperlink,
    /// Its custom fields that have a value.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub custom: crate::FieldValues,
    /// It is of a plan inserted here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<crate::ResourceFrom>,
}

/// A budget as a baseline saved it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BudgetBaseline {
    pub amount: i64,
    /// The days it was spread over then; none when there were more than are kept.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub days: std::collections::BTreeMap<crate::Date, i64>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_nothing(n: &i64) -> bool {
    *n == 0
}

/// The largest budget of a resource of `kind`.
pub fn max_budget(kind: crate::ResourceType) -> i64 {
    match kind {
        crate::ResourceType::Work => crate::MAX_WORK,
        crate::ResourceType::Material => crate::MAX_QUANTITY,
        crate::ResourceType::Cost => crate::MAX_MONEY,
    }
}

impl ResourceDetails {
    pub fn is_empty(&self) -> bool {
        *self == ResourceDetails::default()
    }

    /// Details from a file: cleaned, and cut to what the model holds. Whether anything was cut.
    pub fn fit(&mut self) -> bool {
        // Notes and links as a task's.
        let mut d = Details { notes: std::mem::take(&mut self.notes), hyperlink: std::mem::take(&mut self.hyperlink), ..Details::default() };
        let mut cut = d.fit();
        (self.notes, self.hyperlink) = (d.notes, d.hyperlink);
        for t in [&mut self.email, &mut self.logon, &mut self.code] {
            cut |= t.trim().chars().count() > crate::MAX_RESOURCE_TEXT;
            *t = clean(t);
        }
        cut
    }

    /// Refuses details no command could have set: for a loaded file.
    pub fn check(&self) -> Result<(), ModelError> {
        let mut fitted = self.clone();
        if fitted.fit() || fitted != *self {
            return Err(ModelError::Invalid("its details are too long, or have control characters or blanks at their ends".into()));
        }
        crate::actual_cost::check_days(&self.budget_days)?;
        for (slot, b) in &self.budget_baselines {
            crate::baseline::check_slot(*slot)?;
            crate::actual_cost::check_days(&b.days)?;
        }
        crate::custom::check_values(&self.custom)
    }
}
