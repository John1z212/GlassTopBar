//! Finds a song's cover online for when the player sends none: Spotify leaves some songs without
//! one. Only the title and the artist go out.

use crate::lyrics::{artists_match, clean_track_query, song_name, url_encode_component, WinHttpClient};
use serde_json::Value;

struct Release {
    title: String,
    artist: String,
    album: String,
    picture: String,
}

/// The cover as image bytes; `None` when no source has this very song by this artist.
pub fn find(title: &str, artist: &str, album: &str) -> Option<Vec<u8>> {
    let mut http = WinHttpClient::new();
    let (song, singer) = clean_track_query(title, artist);
    let query = url_encode_component(&format!("{song} {singer}"));
    let sources = [
        ("music.163.com", format!("/api/cloudsearch/pc?s={query}&type=1&limit=10"), netease as fn(&Value) -> Vec<Release>),
        ("itunes.apple.com", format!("/search?term={query}&media=music&entity=song&limit=10"), apple),
    ];
    sources.into_iter().find_map(|(host, path, read)| {
        let (_, body) = http.get(host, &path, "Accept: application/json\r\n").ok().filter(|(status, _)| *status == 200)?;
        let releases = read(&serde_json::from_str(&body).ok()?);
        let (host, path) = picture_address(&pick(&releases, &song, &singer, album)?.picture)?;
        http.get_bytes(host, &path)
    })
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn netease(found: &Value) -> Vec<Release> {
    let songs = found["result"]["songs"].as_array();
    let release = |s: &Value| Release {
        title: text(&s["name"]),
        artist: s["ar"].as_array().into_iter().flatten().map(|a| text(&a["name"])).collect::<Vec<_>>().join(", "),
        album: text(&s["al"]["name"]),
        picture: text(&s["al"]["picUrl"]),
    };
    songs.into_iter().flatten().map(release).collect()
}

fn apple(found: &Value) -> Vec<Release> {
    let songs = found["results"].as_array();
    let release = |s: &Value| Release {
        title: text(&s["trackName"]),
        artist: text(&s["artistName"]),
        album: text(&s["collectionName"]),
        picture: text(&s["artworkUrl100"]),
    };
    songs.into_iter().flatten().map(release).collect()
}

/// The release of this song, best the one on the album that is playing. A wrong cover is worse
/// than none, so the title has to be the same, not just alike.
fn pick<'a>(releases: &'a [Release], song: &str, singer: &str, album: &str) -> Option<&'a Release> {
    let name = song_name(song);
    let same = |r: &&Release| {
        let (title, artist) = clean_track_query(&r.title, &r.artist);
        song_name(&title) == name && artists_match(&artist, singer)
    };
    let found = || releases.iter().filter(same);
    found().find(|r| song_name(&r.album) == song_name(album)).or_else(|| found().next())
}

/// Server and path of a picture, at a size that suits the island. Both services serve every
/// picture from each of their servers.
fn picture_address(url: &str) -> Option<(&'static str, String)> {
    let (server, path) = url.split_once("://")?.1.split_once('/')?;
    if server.ends_with(".music.126.net") {
        Some(("p1.music.126.net", format!("/{path}?param=300y300")))
    } else if server.ends_with(".mzstatic.com") {
        Some(("is1-ssl.mzstatic.com", format!("/{}", path.replace("/100x100bb", "/300x300bb"))))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(title: &str, artist: &str, album: &str) -> Release {
        Release { title: title.into(), artist: artist.into(), album: album.into(), picture: String::new() }
    }

    #[test]
    fn takes_only_the_same_song_and_prefers_its_album() {
        let found = [
            release("Some Song", "Another Band", "Best Of"),
            release("Some Song Pt. 2", "The Singer", "Other"),
            release("Some Song", "The Singer, A Friend", "Single"),
            release("Some Song (feat. A Friend)", "The Singer", "Album Một"),
        ];
        let album = |a| pick(&found, "Some Song", "The Singer", a).map(|r| r.album.as_str());
        assert_eq!(album("Album Một"), Some("Album Một"));
        assert_eq!(album("Unknown"), Some("Single"));
        assert!(pick(&found, "Some", "The Singer", "").is_none());
        assert!(pick(&found, "Some Song", "Someone Else", "").is_none());
    }

    #[test]
    fn reads_both_services() {
        let n = serde_json::json!({"result": {"songs": [{"name": "Title", "ar": [{"name": "First"}, {"name": "Second"}],
            "al": {"name": "Album", "picUrl": "http://p2.music.126.net/a==/1.jpg"}}]}});
        let r = &netease(&n)[0];
        assert_eq!((r.title.as_str(), r.artist.as_str(), r.album.as_str()), ("Title", "First, Second", "Album"));
        assert_eq!(picture_address(&r.picture), Some(("p1.music.126.net", "/a==/1.jpg?param=300y300".into())));
        let a = serde_json::json!({"results": [{"trackName": "T", "artistName": "A", "collectionName": "C",
            "artworkUrl100": "https://is4-ssl.mzstatic.com/image/x.jpg/100x100bb.jpg"}]});
        let path = "/image/x.jpg/300x300bb.jpg".into();
        assert_eq!(picture_address(&apple(&a)[0].picture), Some(("is1-ssl.mzstatic.com", path)));
        assert!(netease(&a).is_empty() && apple(&n).is_empty());
        assert_eq!(picture_address("https://example.com/x.jpg"), None);
    }
}
