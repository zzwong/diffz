//! Keep usable check results even when another row or resource failed.
use crate::{Result, error::read_failure};
use diffz_core::review_details::{CheckCollection, Overview, ReviewNotice};
use serde_json::Value;

pub(crate) fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

pub(crate) fn read_rows<T>(
    overview: &mut Overview,
    resource: &str,
    response: Result<Vec<Value>>,
    parse: impl Fn(&Value) -> Option<T>,
) -> Vec<T> {
    let (rows, notice) = match response {
        Ok(values) => {
            let rows: Vec<_> = values.iter().filter_map(parse).collect();
            if rows.len() == values.len() {
                return rows;
            }
            let resource = resource.to_lowercase();
            (
                rows,
                ReviewNotice::Error(format!("Some {resource} could not be read.")),
            )
        }
        Err(error) => (Vec::new(), read_failure(resource, error)),
    };
    overview.check_collection = Some(CheckCollection::Incomplete);
    // Multiple pipelines can return the same unreadable jobs list.
    if !overview.notices.contains(&notice) {
        overview.notices.push(notice);
    }
    rows
}
