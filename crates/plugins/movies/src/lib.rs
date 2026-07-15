//! Movies/TV tracker plugin: imports titles from configurable TMDB lists with
//! their cast as first-class person and character entities, plus on-demand
//! lookup and single-title import for anything not on the lists.
//!
//! List sync is a full reimport each pass (per-list checkpoints for crash
//! resume; the cursor is cleared at end so every completed pass counts as a
//! full sync). On-demand imports are pinned by the framework and survive
//! sweeps. Episode entities are declared but not imported yet.

use async_trait::async_trait;
use lapidary_plugin_api::manifest::*;
use lapidary_plugin_api::sync::{HttpRequest, SyncCtx, SyncError};
use lapidary_plugin_api::{Candidate, EntityIn, SearchDoc, Tracker};
use serde_json::{json, Value};

/// The movies/TV tracker.
pub struct MoviesPlugin;

const DEFAULT_BASE_URL: &str = "https://api.themoviedb.org/3";
const IMAGE_BASE_URL: &str = "https://image.tmdb.org/t/p/w342";
const BACKDROP_BASE_URL: &str = "https://image.tmdb.org/t/p/w780";
const CAST_LIMIT: usize = 10;
const ALLOWED_LISTS: [&str; 4] = ["popular", "top_rated", "trending", "now_playing"];

fn text_field(id: &str, search: SearchWeight) -> Field {
    Field { id: id.into(), field_type: FieldType::Text, facet: false, sort: false, search }
}

fn image_field(id: &str) -> Field {
    Field {
        id: id.into(),
        field_type: FieldType::Image,
        facet: false,
        sort: false,
        search: SearchWeight::None,
    }
}

fn media_fields() -> Vec<Field> {
    vec![
        text_field("title", SearchWeight::High),
        text_field("synopsis", SearchWeight::Low),
        Field {
            id: "year".into(),
            field_type: FieldType::Number,
            facet: true,
            sort: true,
            search: SearchWeight::None,
        },
        Field {
            id: "genres".into(),
            field_type: FieldType::TextList,
            facet: true,
            sort: false,
            search: SearchWeight::None,
        },
        Field {
            id: "release_date".into(),
            field_type: FieldType::Date,
            facet: false,
            sort: true,
            search: SearchWeight::None,
        },
        image_field("poster"),
        image_field("backdrop"),
        text_field("trailer", SearchWeight::None),
        Field {
            id: "original_language".into(),
            field_type: FieldType::Text,
            facet: true,
            sort: false,
            search: SearchWeight::None,
        },
        Field {
            id: "rating".into(),
            field_type: FieldType::Number,
            facet: false,
            sort: true,
            search: SearchWeight::None,
        },
        number_field("runtime"),
        number_field("seasons"),
        number_field("episodes"),
    ]
}

fn number_field(id: &str) -> Field {
    Field {
        id: id.into(),
        field_type: FieldType::Number,
        facet: false,
        sort: false,
        search: SearchWeight::None,
    }
}

fn viewing_state(progress: ProgressKind) -> StateConfig {
    StateConfig {
        status: vec![
            "plan-to-watch".into(),
            "watching".into(),
            "completed".into(),
            "dropped".into(),
        ],
        rating: Some((1, 10)),
        progress,
        notes: true,
        tags: true,
        custom: vec![],
    }
}

/// Per-list TMDB paths for the movie and TV variants.
fn list_paths(list: &str) -> Result<(String, String), SyncError> {
    match list {
        "popular" => Ok(("movie/popular".into(), "tv/popular".into())),
        "top_rated" => Ok(("movie/top_rated".into(), "tv/top_rated".into())),
        "trending" => Ok(("trending/movie/week".into(), "trending/tv/week".into())),
        "now_playing" => Ok(("movie/now_playing".into(), "tv/on_the_air".into())),
        other => Err(SyncError(format!(
            "unknown list `{other}` (allowed: {})",
            ALLOWED_LISTS.join(", ")
        ))),
    }
}

fn image_url(path: Option<&str>) -> String {
    match path {
        Some(p) if !p.is_empty() => format!("{IMAGE_BASE_URL}{p}"),
        _ => String::new(),
    }
}

#[async_trait]
impl Tracker for MoviesPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "movies".into(),
            name: "Movies & TV".into(),
            attribution: Some(
                "Movie and TV data from The Movie Database (TMDB). This product uses the \
                 TMDB API but is not endorsed or certified by TMDB."
                    .into(),
            ),
            kinds: vec![
                // Movies are watched or not; shows track season/episode.
                Kind {
                    id: "movie".into(),
                    fields: media_fields(),
                    state: viewing_state(ProgressKind::None),
                    primary: true,
                },
                Kind {
                    id: "show".into(),
                    fields: media_fields(),
                    state: viewing_state(ProgressKind::SeasonEpisode),
                    primary: true,
                },
                Kind {
                    id: "episode".into(),
                    fields: vec![
                        text_field("title", SearchWeight::Medium),
                        Field {
                            id: "season".into(),
                            field_type: FieldType::Number,
                            facet: false,
                            sort: true,
                            search: SearchWeight::None,
                        },
                        Field {
                            id: "episode".into(),
                            field_type: FieldType::Number,
                            facet: false,
                            sort: true,
                            search: SearchWeight::None,
                        },
                        Field {
                            id: "air_date".into(),
                            field_type: FieldType::Date,
                            facet: false,
                            sort: true,
                            search: SearchWeight::None,
                        },
                        text_field("synopsis", SearchWeight::None),
                        image_field("still"),
                    ],
                    state: StateConfig {
                        status: vec!["watched".into()],
                        notes: true,
                        tags: true,
                        ..Default::default()
                    },
                    primary: false,
                },
                Kind {
                    id: "person".into(),
                    fields: vec![text_field("name", SearchWeight::High), image_field("photo")],
                    state: StateConfig { tags: true, notes: true, ..Default::default() },
                    primary: false,
                },
                Kind {
                    id: "character".into(),
                    // Characters wear their actor's face.
                    fields: vec![text_field("name", SearchWeight::High), image_field("photo")],
                    state: StateConfig { tags: true, notes: true, ..Default::default() },
                    primary: false,
                },
            ],
            relations: vec![
                Relation { id: "part-of".into(), from_kind: "episode".into(), to_kind: "show".into() },
                Relation {
                    id: "appears-in".into(),
                    from_kind: "character".into(),
                    to_kind: "movie".into(),
                },
                Relation {
                    id: "appears-in-show".into(),
                    from_kind: "character".into(),
                    to_kind: "show".into(),
                },
                Relation {
                    id: "played-by".into(),
                    from_kind: "character".into(),
                    to_kind: "person".into(),
                },
            ],
            config: vec![
                ConfigField {
                    id: "api_key".into(),
                    field_type: FieldType::Text,
                    secret: true,
                    required: true,
                },
                ConfigField {
                    id: "pages".into(),
                    field_type: FieldType::Number,
                    secret: false,
                    required: false,
                },
                ConfigField {
                    id: "lists".into(),
                    field_type: FieldType::TextList,
                    secret: false,
                    required: false,
                },
                ConfigField {
                    id: "base_url".into(),
                    field_type: FieldType::Text,
                    secret: false,
                    required: false,
                },
            ],
            views: vec![View {
                id: "anime".into(),
                name: "Anime".into(),
                kinds: vec!["show".into(), "movie".into()],
                filters: json!([
                    { "field": "genres", "op": "contains", "value": "Animation" },
                    { "field": "original_language", "op": "in", "value": ["ja"] }
                ]),
            }],
        }
    }

    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        let tmdb = Tmdb::from_config(ctx.config())?;
        let lists = tmdb.lists.clone();
        // Validate every configured list before doing any work.
        for list in &lists {
            list_paths(list)?;
        }

        // Resume at list granularity: {"list": N} points at the next list.
        let start = ctx
            .cursor()
            .and_then(|c| c["list"].as_i64())
            .unwrap_or(0)
            .clamp(0, lists.len() as i64) as usize;

        for (index, list) in lists.iter().enumerate().skip(start) {
            let (movie_path, tv_path) = list_paths(list)?;
            for page in 1..=tmdb.pages {
                tmdb.sync_list_page(ctx, "movie", &movie_path, page).await?;
                tmdb.sync_list_page(ctx, "tv", &tv_path, page).await?;
            }
            ctx.checkpoint(json!({ "list": index + 1 })).await?;
        }

        // Completed full pass: clear the cursor so the next run is full too.
        ctx.checkpoint(Value::Null).await?;
        Ok(())
    }

    fn supports_lookup(&self) -> bool {
        true
    }

    async fn lookup(
        &self,
        query: &str,
        ctx: &mut dyn SyncCtx,
    ) -> Result<Vec<Candidate>, SyncError> {
        let tmdb = Tmdb::from_config(ctx.config())?;
        let body = tmdb
            .get(ctx, &format!("search/multi?query={}", urlencode(query)))
            .await?;
        let mut candidates = Vec::new();
        for item in body["results"].as_array().into_iter().flatten() {
            let media = item["media_type"].as_str().unwrap_or("");
            if media != "movie" && media != "tv" {
                continue;
            }
            let Some(id) = item["id"].as_i64() else { continue };
            let (title, date) = title_and_date(item, media);
            candidates.push(Candidate {
                reference: format!("{media}:{id}"),
                kind: if media == "movie" { "movie".into() } else { "show".into() },
                title,
                subtitle: date.get(0..4).map(str::to_owned),
            });
        }
        Ok(candidates)
    }

    async fn import_one(
        &self,
        reference: &str,
        ctx: &mut dyn SyncCtx,
    ) -> Result<String, SyncError> {
        let tmdb = Tmdb::from_config(ctx.config())?;
        let (media, tmdb_id) = reference
            .split_once(':')
            .filter(|(m, id)| (*m == "movie" || *m == "tv") && id.parse::<i64>().is_ok())
            .ok_or_else(|| SyncError(format!("bad reference `{reference}`")))?;
        let detail = tmdb.get(ctx, &format!("{media}/{tmdb_id}")).await?;
        let tmdb_id: i64 = tmdb_id.parse().expect("validated above");
        tmdb.upsert_title(ctx, media, tmdb_id, &detail).await
    }
}

/// Config-derived TMDB access: base URL, key, and sync knobs.
struct Tmdb {
    base: String,
    api_key: String,
    pages: i64,
    lists: Vec<String>,
}

impl Tmdb {
    fn from_config(config: Value) -> Result<Self, SyncError> {
        let api_key = config["api_key"]
            .as_str()
            .ok_or_else(|| SyncError("missing api_key".into()))?
            .to_owned();
        let lists = match config["lists"].as_array() {
            Some(values) if !values.is_empty() => values
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            _ => vec!["popular".to_owned()],
        };
        Ok(Self {
            base: config["base_url"].as_str().unwrap_or(DEFAULT_BASE_URL).to_owned(),
            api_key,
            pages: config["pages"].as_i64().unwrap_or(1).clamp(1, 20),
            lists,
        })
    }

    /// GET `{base}/{path}` with the api_key appended, parsed as JSON.
    async fn get(&self, ctx: &mut dyn SyncCtx, path: &str) -> Result<Value, SyncError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let url = format!("{}/{path}{separator}api_key={}", self.base, self.api_key);
        let response = ctx
            .http(HttpRequest { method: "GET".into(), url: url.clone(), headers: vec![], body: None })
            .await?;
        if response.status != 200 {
            return Err(SyncError(format!("TMDB {url} returned {}", response.status)));
        }
        serde_json::from_str(&response.body)
            .map_err(|e| SyncError(format!("bad JSON from {url}: {e}")))
    }

    async fn sync_list_page(
        &self,
        ctx: &mut dyn SyncCtx,
        media: &str,
        path: &str,
        page: i64,
    ) -> Result<(), SyncError> {
        let body = self.get(ctx, &format!("{path}?page={page}")).await?;
        let ids: Vec<i64> = body["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["id"].as_i64())
            .collect();
        for tmdb_id in ids {
            // Detail carries genres, rating, runtime, and season extents that
            // list items lack.
            let detail = self.get(ctx, &format!("{media}/{tmdb_id}")).await?;
            self.upsert_title(ctx, media, tmdb_id, &detail).await?;
        }
        Ok(())
    }

    /// Shared by list sync and on-demand import: upserts the title entity
    /// from its TMDB detail document, then its cast and trailer.
    async fn upsert_title(
        &self,
        ctx: &mut dyn SyncCtx,
        media: &str,
        tmdb_id: i64,
        detail: &Value,
    ) -> Result<String, SyncError> {
        let kind = if media == "movie" { "movie" } else { "show" };
        let external_id = format!("tmdb:{media}:{tmdb_id}");
        let (title, date) = title_and_date(detail, media);
        let year = date.get(0..4).and_then(|y| y.parse::<i64>().ok());
        let genres: Vec<String> = detail["genres"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g["name"].as_str().map(str::to_owned))
            .collect();
        let trailer = self.trailer(ctx, media, tmdb_id).await?;

        let mut fields = json!({
            "title": title,
            "synopsis": detail["overview"].as_str().unwrap_or(""),
            "year": year,
            "genres": genres,
            "release_date": date,
            "poster": image_url(detail["poster_path"].as_str()),
            "backdrop": match detail["backdrop_path"].as_str() {
                Some(p) if !p.is_empty() => format!("{BACKDROP_BASE_URL}{p}"),
                _ => String::new(),
            },
            "trailer": trailer,
            "original_language": detail["original_language"].as_str().unwrap_or(""),
            "rating": detail["vote_average"].as_f64().map(|v| (v * 10.0).round() / 10.0),
        });
        if media == "movie" {
            fields["runtime"] = detail["runtime"].clone();
        } else {
            fields["seasons"] = detail["number_of_seasons"].clone();
            fields["episodes"] = detail["number_of_episodes"].clone();
        }

        ctx.upsert(EntityIn {
            kind: kind.into(),
            external_id: external_id.clone(),
            fields,
            search: SearchDoc::default(),
        })
        .await?;

        self.sync_credits(ctx, media, tmdb_id, &external_id).await?;
        if media == "tv" {
            let seasons = detail["number_of_seasons"].as_i64().unwrap_or(0).clamp(0, 30);
            self.sync_episodes(ctx, tmdb_id, &external_id, seasons).await?;
        }
        Ok(external_id)
    }

    /// Imports every episode of a show, one season call each, linked
    /// part-of the show.
    async fn sync_episodes(
        &self,
        ctx: &mut dyn SyncCtx,
        tmdb_id: i64,
        show_external_id: &str,
        seasons: i64,
    ) -> Result<(), SyncError> {
        for season_number in 1..=seasons {
            let body = self.get(ctx, &format!("tv/{tmdb_id}/season/{season_number}")).await?;
            for ep in body["episodes"].as_array().into_iter().flatten() {
                let Some(ep_id) = ep["id"].as_i64() else { continue };
                let episode_external = format!("tmdb:episode:{ep_id}");
                ctx.upsert(EntityIn {
                    kind: "episode".into(),
                    external_id: episode_external.clone(),
                    fields: json!({
                        "title": ep["name"].as_str().unwrap_or("(untitled)"),
                        "season": season_number,
                        "episode": ep["episode_number"],
                        "air_date": ep["air_date"].as_str().unwrap_or(""),
                        "synopsis": ep["overview"].as_str().unwrap_or(""),
                        "still": image_url(ep["still_path"].as_str()),
                    }),
                    search: SearchDoc::default(),
                })
                .await?;
                ctx.link(&episode_external, "part-of", show_external_id).await?;
            }
        }
        Ok(())
    }

    /// First YouTube trailer for the title, or empty.
    async fn trailer(
        &self,
        ctx: &mut dyn SyncCtx,
        media: &str,
        tmdb_id: i64,
    ) -> Result<String, SyncError> {
        let body = self.get(ctx, &format!("{media}/{tmdb_id}/videos")).await?;
        Ok(body["results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["site"] == "YouTube" && v["type"] == "Trailer")
            .and_then(|v| v["key"].as_str())
            .map(|key| format!("https://www.youtube.com/watch?v={key}"))
            .unwrap_or_default())
    }

    async fn sync_credits(
        &self,
        ctx: &mut dyn SyncCtx,
        media: &str,
        tmdb_id: i64,
        media_external_id: &str,
    ) -> Result<(), SyncError> {
        let (path, appears_in) = if media == "movie" {
            (format!("movie/{tmdb_id}/credits"), "appears-in")
        } else {
            (format!("tv/{tmdb_id}/aggregate_credits"), "appears-in-show")
        };
        let body = self.get(ctx, &path).await?;
        let cast = body["cast"].as_array().cloned().unwrap_or_default();

        for entry in cast.iter().take(CAST_LIMIT) {
            let Some(person_id) = entry["id"].as_i64() else { continue };
            let Some(person_name) = entry["name"].as_str() else { continue };
            // Movie credits carry character/credit_id directly; aggregate TV
            // credits nest them under roles.
            let (character, credit_id) = if media == "movie" {
                (entry["character"].as_str(), entry["credit_id"].as_str())
            } else {
                let role = &entry["roles"][0];
                (role["character"].as_str(), role["credit_id"].as_str())
            };
            let (Some(character), Some(credit_id)) = (character, credit_id) else { continue };
            if character.is_empty() {
                continue;
            }

            let person_external = format!("tmdb:person:{person_id}");
            let character_external = format!("tmdb:char:{credit_id}");

            ctx.upsert(EntityIn {
                kind: "person".into(),
                external_id: person_external.clone(),
                fields: json!({
                    "name": person_name,
                    "photo": image_url(entry["profile_path"].as_str()),
                }),
                search: SearchDoc::default(),
            })
            .await?;
            ctx.upsert(EntityIn {
                kind: "character".into(),
                external_id: character_external.clone(),
                fields: json!({
                    "name": character,
                    "photo": image_url(entry["profile_path"].as_str()),
                }),
                search: SearchDoc::default(),
            })
            .await?;
            ctx.link(&character_external, appears_in, media_external_id).await?;
            ctx.link(&character_external, "played-by", &person_external).await?;
        }
        Ok(())
    }
}

fn title_and_date(item: &Value, media: &str) -> (String, String) {
    let title = item[if media == "movie" { "title" } else { "name" }]
        .as_str()
        .unwrap_or("(untitled)")
        .to_owned();
    let date = item[if media == "movie" { "release_date" } else { "first_air_date" }]
        .as_str()
        .unwrap_or("")
        .to_owned();
    (title, date)
}

/// Minimal percent-encoding for query values.
fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}
