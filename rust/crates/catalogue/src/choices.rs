//! What the person chose for catalogues. The names are the phones', so a
//! backup brings them along.

use base::{settings::Settings, store};
use serde::{Deserialize, Serialize};

use crate::ids::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    AniList,
    Mal,
    Tmdb,
    Simkl,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::AniList, Self::Mal, Self::Tmdb, Self::Simkl];

    pub fn name(self) -> &'static str {
        match self {
            Self::AniList => "AniList",
            Self::Mal => "MyAnimeList",
            Self::Tmdb => "TMDB",
            Self::Simkl => "Simkl",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::AniList => "anilist",
            Self::Mal => "mal",
            Self::Tmdb => "tmdb",
            Self::Simkl => "simkl",
        }
    }

    pub fn is_for(self, kind: Kind) -> bool {
        matches!(self, Self::Tmdb | Self::Simkl) == kind.is_film()
    }

    /// Genres, years and so on. The others can only search for a name.
    pub fn has_filters(self) -> bool {
        matches!(self, Self::AniList | Self::Tmdb)
    }

    /// The one to ask when this one doesn't answer.
    pub fn other(self) -> Self {
        match self {
            Self::AniList => Self::Mal,
            Self::Mal => Self::AniList,
            Self::Tmdb => Self::Simkl,
            Self::Simkl => Self::Tmdb,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Romaji,
    English,
    Native,
}

/// What fills the home page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Home {
    #[default]
    Catalogue,
    /// One source, by its key.
    Source(String),
    Stremio,
}

pub struct Choices<'a>(Settings<'a>);

impl<'a> Choices<'a> {
    pub fn new(settings: Settings<'a>) -> Self {
        Self(settings)
    }

    pub fn provider(&self, kind: Kind) -> Provider {
        let (key, normal) = if kind.is_film() {
            ("metadata_provider.video", Provider::Tmdb)
        } else {
            ("metadata_provider.anime", Provider::AniList)
        };
        let chosen = self.0.get::<Provider>(key);
        chosen.filter(|one| one.is_for(kind)).unwrap_or(normal)
    }

    pub fn set_provider(&self, provider: Provider) -> store::Result<()> {
        let key = match provider {
            Provider::AniList | Provider::Mal => "metadata_provider.anime",
            Provider::Tmdb | Provider::Simkl => "metadata_provider.video",
        };
        self.0.set(key, &provider)
    }

    pub fn language(&self) -> Language {
        let chosen = self.0.get("metadata_provider.titleLanguage");
        chosen.unwrap_or_default()
    }

    pub fn set_language(&self, language: Language) -> store::Result<()> {
        self.0.set("metadata_provider.titleLanguage", &language)
    }

    pub fn home(&self) -> Home {
        self.0.get("home.catalogue").unwrap_or_default()
    }

    pub fn set_home(&self, home: &Home) -> store::Result<()> {
        self.0.set("home.catalogue", home)
    }

    /// Whether the person wants titles for adults in the catalogues.
    pub fn adult(&self) -> bool {
        self.0.get("playback_prefs.adultMetadata").unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use base::store::Store;

    use super::*;

    #[test]
    fn reads_what_a_phone_chose() {
        let store = Store::in_memory().unwrap();
        let settings = Settings::new(&store);
        let choices = Choices::new(settings);
        assert_eq!(choices.provider(Kind::Manga), Provider::AniList);
        assert_eq!(choices.provider(Kind::Tv), Provider::Tmdb);
        settings.set("metadata_provider.anime", "mal").unwrap();
        settings.set("metadata_provider.video", "simkl").unwrap();
        settings
            .set("metadata_provider.titleLanguage", "native")
            .unwrap();
        assert_eq!(choices.provider(Kind::Novel), Provider::Mal);
        assert_eq!(choices.provider(Kind::Movie), Provider::Simkl);
        assert_eq!(choices.language(), Language::Native);
        settings.set("metadata_provider.video", "mal").unwrap();
        assert_eq!(choices.provider(Kind::Movie), Provider::Tmdb);
        assert_eq!(choices.home(), Home::Catalogue);
        choices.set_home(&Home::Source("cs:A".into())).unwrap();
        assert_eq!(choices.home(), Home::Source("cs:A".into()));
    }
}
