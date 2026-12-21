use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // full_name is kept for a later profile view
pub struct User {
    pub id: u64,
    pub username: String,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub permalink_url: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub likes_count: Option<u64>,
    #[serde(default)]
    pub playlist_count: Option<u64>,
    #[serde(default)]
    pub followings_count: Option<u64>,
    #[serde(default)]
    pub followers_count: Option<u64>,
    #[serde(default)]
    pub track_count: Option<u64>,
    /// Profile bio, shown on the artist's About tab.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub city: Option<String>,
}

/// A link on an artist's profile (Instagram, Bandcamp, a website...).
#[derive(Debug, Clone, Deserialize)]
pub struct WebProfile {
    #[serde(default)]
    pub network: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: String,
}

/// The cut-down user object embedded in tracks, playlists and activities.
#[derive(Debug, Clone, Deserialize)]
pub struct MiniUser {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub permalink_url: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // media/track_authorization/waveform_url are used from milestone 3
pub struct Track {
    pub id: u64,
    pub title: String,
    /// Milliseconds.
    #[serde(default)]
    pub duration: u64,
    #[serde(default)]
    pub permalink_url: String,
    #[serde(default)]
    pub artwork_url: Option<String>,
    pub user: MiniUser,
    /// ALLOW / MONETIZE play fully, SNIP is a 30 s preview (Go+), BLOCK is unavailable.
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub streamable: Option<bool>,
    #[serde(default)]
    pub media: Option<Media>,
    #[serde(default)]
    pub track_authorization: Option<String>,
    #[serde(default)]
    pub waveform_url: Option<String>,
    /// The artist lets people download the original file from SoundCloud.
    #[serde(default)]
    pub downloadable: Option<bool>,
    #[serde(default)]
    pub has_downloads_left: Option<bool>,
    /// The artist's own "buy" / "free download" link (Bandcamp, Hypeddit...).
    #[serde(default)]
    pub purchase_url: Option<String>,
    #[serde(default)]
    pub purchase_title: Option<String>,
    /// Shown on the track page.
    #[serde(default)]
    pub playback_count: Option<u64>,
    #[serde(default)]
    pub likes_count: Option<u64>,
    #[serde(default)]
    pub reposts_count: Option<u64>,
    #[serde(default)]
    pub comment_count: Option<u64>,
    /// ISO date it was released/published (`display_date`, else `created_at`).
    #[serde(default)]
    pub display_date: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Set for the user's own music files (never from SoundCloud).
    #[serde(skip)]
    pub local_path: Option<String>,
}

/// A download the artist offers for a track.
#[derive(Debug, PartialEq, Eq)]
pub enum Download<'a> {
    /// The original file, straight from SoundCloud.
    File,
    /// A page the artist links to (often a "free download" gate or a store).
    Link { url: &'a str, label: &'a str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Playable,
    /// Only a preview clip is streamable (Go+ content).
    Preview,
    /// Geo-blocked, removed or otherwise not streamable.
    Blocked,
    /// Only offered as DRM-encrypted streams, which only SoundCloud's own
    /// players (the website, its apps) can decrypt.
    Drm,
}

impl Track {
    pub fn availability(&self) -> Availability {
        match self.policy.as_deref() {
            Some("BLOCK") => Availability::Blocked,
            Some("SNIP") => Availability::Preview,
            _ if self.streamable == Some(false) => Availability::Blocked,
            _ if self.drm_only() => Availability::Drm,
            _ => Availability::Playable,
        }
    }

    /// What the artist offers to download, if anything. Cumulus only ever
    /// downloads files artists chose to offer; it never saves streams.
    pub fn download(&self) -> Option<Download<'_>> {
        if self.downloadable == Some(true) && self.has_downloads_left != Some(false) {
            return Some(Download::File);
        }
        let url = self.purchase_url.as_deref().map(str::trim).filter(|u| u.starts_with("http"))?;
        let label = self.purchase_title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("Buy / download");
        Some(Download::Link { url, label })
    }

    /// Only the details for showing it in a list (from the listening log):
    /// the rest has to be fetched before it can play.
    pub fn is_stub(&self) -> bool {
        self.media.is_none() && self.local_path.is_none()
    }

    /// Every full stream is encrypted (label/distributor content).
    fn drm_only(&self) -> bool {
        let Some(media) = &self.media else { return false };
        let full = || media.transcodings.iter().filter(|t| !t.snipped);
        full().any(|t| t.format.protocol.contains("encrypted"))
            && !full().any(|t| matches!(t.format.protocol.as_str(), "hls" | "progressive"))
    }

    /// Track artwork, falling back to the uploader's avatar like soundcloud.com does.
    pub fn artwork(&self) -> Option<&str> {
        self.artwork_url.as_deref().or(self.user.avatar_url.as_deref())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct Media {
    #[serde(default)]
    pub transcodings: Vec<Transcoding>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct Transcoding {
    pub url: String,
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub snipped: bool,
    pub format: TranscodingFormat,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct TranscodingFormat {
    pub protocol: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Playlist {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub permalink_url: String,
    #[serde(default)]
    pub artwork_url: Option<String>,
    pub user: MiniUser,
    #[serde(default)]
    pub track_count: u32,
    #[serde(default)]
    pub is_album: bool,
    /// Only present when fetching a single playlist.
    #[serde(default)]
    pub tracks: Vec<PlaylistEntry>,
}

impl Playlist {
    pub fn artwork(&self) -> Option<&str> {
        self.artwork_url.as_deref().or(self.user.avatar_url.as_deref())
    }
}

/// A single playlist response includes only its first few tracks in full;
/// the rest are `{id, ...}` stubs that are filled in via `/tracks?ids=`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum PlaylistEntry {
    Full(Track),
    Stub { id: u64 },
}

/// One entry of the like list or the play history.
#[derive(Debug, Clone, Deserialize)]
pub struct TrackLike {
    pub track: Option<Track>,
    /// Play history only: when (unix milliseconds).
    #[serde(default)]
    pub played_at: Option<u64>,
}

/// Stream, reposts and library entries share this shape.
#[derive(Debug, Clone, Deserialize)]
pub struct Activity {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub track: Option<Track>,
    #[serde(default)]
    pub playlist: Option<Playlist>,
    #[serde(default)]
    pub user: Option<MiniUser>,
}

/// A page of a paginated collection.
#[derive(Debug, Clone, Deserialize)]
pub struct Page<T> {
    #[serde(default = "Vec::new")]
    pub collection: Vec<T>,
    #[serde(default)]
    pub next_href: Option<String>,
}

/// One row of the SoundCloud home page ("Mixed for you", "Made for you", ...).
#[derive(Debug, Clone, Deserialize)]
pub struct Selection {
    #[serde(default)]
    pub title: String,
    /// e.g. `soundcloud:selections:your-moods`
    #[serde(default)]
    pub urn: String,
    pub items: Page<HomeItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum HomeItem {
    /// A generated mix / station ("Your Mix 1", "Daily Drops", ...).
    #[serde(rename = "system-playlist")]
    Mix(SystemPlaylist),
    #[serde(rename = "playlist")]
    Playlist(Playlist),
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SystemPlaylist {
    pub urn: String,
    #[serde(default)]
    pub title: String,
    /// Usually the artists in the mix.
    #[serde(default)]
    pub short_description: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub calculated_artwork_url: Option<String>,
    #[serde(default)]
    pub permalink_url: String,
    /// Track id stubs; fetched in full as they come into view.
    #[serde(default)]
    pub tracks: Vec<PlaylistEntry>,
}

impl SystemPlaylist {
    pub fn artwork(&self) -> Option<&str> {
        self.calculated_artwork_url.as_deref().or(self.artwork_url.as_deref())
    }

    pub fn subtitle(&self) -> &str {
        self.short_description.as_deref().or(self.description.as_deref()).unwrap_or_default()
    }

    pub fn track_ids(&self) -> Vec<u64> {
        self.tracks
            .iter()
            .map(|e| match e {
                PlaylistEntry::Full(t) => t.id,
                PlaylistEntry::Stub { id } => *id,
            })
            .collect()
    }

    /// Mixes have no numeric id; derive a stable one from the URN so a mix
    /// can be shown with the playlist view.
    pub fn local_id(&self) -> u64 {
        mix_id(&self.urn)
    }

    /// As a playlist header (title, artwork, link back to SoundCloud).
    pub fn as_playlist(&self) -> Playlist {
        // Cumulus's own mixes (built from your listening on this computer).
        let ours = self.urn.starts_with("cumulus:");
        Playlist {
            id: self.local_id(),
            title: self.title.clone(),
            permalink_url: self.permalink_url.clone(),
            artwork_url: self.artwork().map(str::to_string),
            user: MiniUser {
                id: 0,
                username: if ours { "Cumulus" } else { "SoundCloud" }.into(),
                permalink_url: if ours { String::new() } else { "https://soundcloud.com/discover".into() },
                avatar_url: None,
            },
            track_count: self.tracks.len() as u32,
            is_album: false,
            tracks: Vec::new(),
        }
    }
}

/// A mix's `local_id`, from its URN.
pub fn mix_id(urn: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in urn.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    h | 1 << 63 // never collides with real (small) playlist ids
}

/// Rewrites a SoundCloud artwork/avatar URL to a given size variant,
/// e.g. `t67x67` or `t300x300` (the API returns the 100 px `large` one).
pub fn sized_art(url: &str, size: &str) -> String {
    match url.rfind("-large.") {
        Some(i) => format!("{}-{size}.{}", &url[..i], &url[i + "-large.".len()..]),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_entries_full_and_stub() {
        let json = r#"{"id":1,"title":"p","user":{"id":2,"username":"u"},"track_count":2,"tracks":[
            {"id":10,"title":"t","user":{"id":3,"username":"a"},"policy":"MONETIZE"},
            {"id":11,"kind":"track","monetization_model":"BLACKBOX","policy":"SNIP"}]}"#;
        let p: Playlist = serde_json::from_str(json).unwrap();
        assert!(matches!(p.tracks[0], PlaylistEntry::Full(_)));
        assert!(matches!(p.tracks[1], PlaylistEntry::Stub { id: 11 }));
    }

    #[test]
    fn home_items() {
        let json = r#"{"collection":[{"title":"Mixed for you","items":{"collection":[
            {"kind":"system-playlist","urn":"soundcloud:system-playlists:your-moods:1:1","title":"Your Mix 1",
             "short_description":"a, b","tracks":[{"id":5,"kind":"track","policy":"ALLOW"}]},
            {"kind":"playlist","id":7,"title":"p","user":{"username":"u"},"track_count":2},
            {"kind":"something-new"}]}}]}"#;
        let page: Page<Selection> = serde_json::from_str(json).unwrap();
        let items = &page.collection[0].items.collection;
        let HomeItem::Mix(m) = &items[0] else { panic!("mix") };
        assert_eq!((m.track_ids(), m.subtitle()), (vec![5], "a, b"));
        assert!(m.local_id() > 1 << 62);
        assert!(matches!(items[1], HomeItem::Playlist(_)));
        assert!(matches!(items[2], HomeItem::Other));
    }

    #[test]
    fn drm_only_tracks() {
        let track = |protocols: &[&str]| -> Track {
            let tc: Vec<String> = protocols
                .iter()
                .map(|p| format!(r#"{{"url":"u","preset":"aac_160k","snipped":false,"format":{{"protocol":"{p}","mime_type":"audio/mp4"}}}}"#))
                .collect();
            let json = format!(
                r#"{{"id":1,"title":"t","user":{{"username":"u"}},"policy":"MONETIZE","media":{{"transcodings":[{}]}}}}"#,
                tc.join(",")
            );
            serde_json::from_str(&json).unwrap()
        };
        assert_eq!(track(&["cbc-encrypted-hls", "ctr-encrypted-hls"]).availability(), Availability::Drm);
        assert_eq!(track(&["hls", "ctr-encrypted-hls"]).availability(), Availability::Playable);
        assert_eq!(track(&["hls"]).availability(), Availability::Playable);
    }

    #[test]
    fn download_offers() {
        let track = |extra: &str| -> Track {
            serde_json::from_str(&format!(r#"{{"id":1,"title":"t","user":{{"username":"u"}}{extra}}}"#)).unwrap()
        };
        assert_eq!(track("").download(), None);
        assert_eq!(track(r#","downloadable":true,"has_downloads_left":true"#).download(), Some(Download::File));
        // Download limit used up: fall back to the artist's link, if any.
        assert_eq!(track(r#","downloadable":true,"has_downloads_left":false"#).download(), None);
        assert_eq!(
            track(r#","downloadable":null,"purchase_url":"https://hypeddit.com/x","purchase_title":"FREE DOWNLOAD""#).download(),
            Some(Download::Link { url: "https://hypeddit.com/x", label: "FREE DOWNLOAD" })
        );
        assert_eq!(
            track(r##","purchase_url":"https://bandcamp.com/x","purchase_title":" ""##).download(),
            Some(Download::Link { url: "https://bandcamp.com/x", label: "Buy / download" })
        );
        assert_eq!(track(r##","purchase_url":" ""##).download(), None);
    }

    #[test]
    fn art_sizes() {
        assert_eq!(
            sized_art("https://i1.sndcdn.com/artworks-abc-large.jpg", "t67x67"),
            "https://i1.sndcdn.com/artworks-abc-t67x67.jpg"
        );
        assert_eq!(sized_art("https://x/y.png", "t67x67"), "https://x/y.png");
    }
}
