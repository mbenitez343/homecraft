//! The orders the app list can be in.

use crate::catalog::Entry;
use std::cmp::Reverse;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Name,
    /// Apps with an update, then the other installed ones, then the rest.
    Installed,
    Size,
    /// When the version on offer was released.
    Date,
    Downloads,
    Stars,
}

impl Order {
    pub const ALL: [Order; 6] = [
        Order::Name,
        Order::Installed,
        Order::Size,
        Order::Date,
        Order::Downloads,
        Order::Stars,
    ];

    /// How the config file names it.
    pub fn slug(self) -> &'static str {
        match self {
            Order::Name => "name",
            Order::Installed => "installed",
            Order::Size => "size",
            Order::Date => "date",
            Order::Downloads => "downloads",
            Order::Stars => "stars",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.slug() == slug)
    }

    /// The figure `e` is ordered by, when this order has one and `e` says it.
    /// `date` is the release date of the version on offer, `YYYY-MM-DD`.
    pub fn figure(self, e: &Entry, date: Option<&str>) -> Option<u64> {
        match self {
            Order::Name | Order::Installed => None,
            Order::Size => e.package.manifest.as_ref()?.ipk_size,
            Order::Date => {
                let digits: String = date?.chars().filter(char::is_ascii_digit).collect();
                digits.parse().ok()
            }
            Order::Downloads => e.package.downloads,
            Order::Stars => e.package.stars,
        }
    }

    /// Sort `entries`, equal ones by name. The largest, newest or most popular
    /// go first, or last when `reversed`; those that do not say it go at the end
    /// either way.
    pub fn sort<'a>(
        self,
        entries: &mut [Entry],
        reversed: bool,
        date: impl Fn(&Entry) -> Option<&'a str>,
    ) {
        entries.sort_by_cached_key(|e| e.package.title.to_lowercase());
        match self {
            Order::Name if reversed => entries.reverse(),
            Order::Name => {}
            Order::Installed => entries.sort_by_key(|e| {
                let group = match (e.has_update(), e.installed.is_some()) {
                    (true, _) => 0,
                    (_, true) => 1,
                    _ => 2,
                };
                if reversed { 2 - group } else { group }
            }),
            _ => entries.sort_by_cached_key(|e| {
                let figure = self.figure(e, date(e));
                let least_first = if reversed { figure } else { None };
                (figure.is_none(), least_first, Reverse(figure))
            }),
        }
    }
}
