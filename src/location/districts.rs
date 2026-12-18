//! AreaCity city and district centers. The embedded file is grouped by city.
use super::Place;

#[derive(Clone, Copy)]
struct Name<'a> {
    full: &'a str,
    short: &'a str,
    pinyin: &'a str,
}

impl Name<'_> {
    fn strip<'a>(&self, query: &'a str) -> Option<&'a str> {
        query
            .strip_prefix(self.full)
            .or_else(|| query.strip_prefix(self.short))
            .or_else(|| query.strip_prefix(self.pinyin))
    }
}

struct Area<'a> {
    province: &'a str,
    city: Name<'a>,
    district: Name<'a>,
    latitude: &'a str,
    longitude: &'a str,
}

impl<'a> Area<'a> {
    fn parse(row: &'a str) -> Option<Self> {
        let mut fields = row.split('\t');
        let province = fields.next()?;
        let mut name = || {
            Some(Name {
                full: fields.next()?,
                short: fields.next()?,
                pinyin: fields.next()?,
            })
        };
        Some(Self {
            province,
            city: name()?,
            district: name()?,
            latitude: fields.next()?,
            longitude: fields.next()?,
        })
    }

    fn place(&self) -> Option<Place> {
        let (name, region) = if self.district.full.is_empty() {
            (self.city.short, self.province.to_owned())
        } else if self.city.full == self.province {
            (self.district.full, self.city.full.to_owned())
        } else {
            (
                self.district.full,
                format!("{} · {}", self.city.full, self.province),
            )
        };
        Some(Place {
            name: name.to_owned(),
            region,
            latitude: self.latitude.parse().ok()?,
            longitude: self.longitude.parse().ok()?,
            source: "AreaCity",
        })
    }

    fn matches(&self, query: &str) -> bool {
        let district = self.district;
        let by_name = |q: &str| {
            // A city name also lists its districts. Exact district matches take
            // precedence over treating a shared prefix as the city name.
            let exact = |term: &str| !district.full.is_empty() && district.strip(term) == Some("");
            exact(q)
                || self
                    .city
                    .strip(q)
                    .is_some_and(|rest| rest.is_empty() || exact(rest))
        };
        by_name(query)
            || query.strip_prefix(self.province).is_some_and(by_name)
            || query
                .strip_prefix(self.province.trim_end_matches(['省', '市']))
                .is_some_and(by_name)
    }
}

fn normalize(query: &str) -> String {
    query
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '·' | ',' | '，' | '-' | '\''))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn areas() -> impl Iterator<Item = Area<'static>> {
    include_str!("../../data/weather-locations.tsv")
        .lines()
        .skip(1)
        .filter_map(Area::parse)
}

pub(super) fn search(query: &str) -> Vec<Place> {
    let query = normalize(query);
    let mut matches = Vec::new();
    for area in areas().filter(|a| a.matches(&query)) {
        let Some(place) = area.place() else { continue };
        let rank = if area.district.full.is_empty() {
            0 // City itself, followed by namesakes and then its districts.
        } else if area.district.strip(&query) == Some("") {
            1
        } else {
            2
        };
        matches.push((rank, place));
    }
    matches.sort_by_key(|m| m.0);
    matches.into_iter().map(|(_, place)| place).collect()
}

pub(super) fn nearby(city: Place) -> Vec<Place> {
    let query = normalize(&city.name);
    let mut districts = areas()
        .filter(|area| !area.district.full.is_empty() && area.city.strip(&query) == Some(""))
        .filter_map(|area| area.place())
        .collect::<Vec<_>>();
    // An IP coordinate can be the city's default center. Keep it selectable
    // and use distance only to order the alternatives within that city.
    let longitude_scale = city.latitude.to_radians().cos();
    let distance = |place: &Place| {
        (place.latitude - city.latitude).hypot((place.longitude - city.longitude) * longitude_scale)
    };
    districts.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    std::iter::once(city).chain(districts).collect()
}
