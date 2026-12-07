//! The mapping of the coverage page of the link to the project card (R-148, R-149).

use kapel_link::CoveragePage;

use crate::data::card::Coverage;

pub(super) fn coverage(page: CoveragePage) -> Coverage {
    let gaps = page.gaps.into_iter().map(|gap| (gap.topic, gap.note));
    Coverage {
        gaps: gaps.collect(),
        untested: page.untested,
        total: page.total,
        share_percent: page.share_percent,
        traced: page.traced,
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{CoverageGap, Done, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn a_gap_and_an_untested_number_are_mapped() {
        let page = Page::ProjectCoverage(CoveragePage {
            gaps: vec![CoverageGap {
                topic: "Backups".to_owned(),
                note: "gap".to_owned(),
            }],
            untested: vec![3],
            total: 3,
            share_percent: 33,
            traced: true,
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.coverage("p");
        let expected = Coverage {
            gaps: vec![("Backups".to_owned(), "gap".to_owned())],
            untested: vec![3],
            total: 3,
            share_percent: 33,
            traced: true,
        };
        assert_eq!(shown, Some(expected));
    }
}
