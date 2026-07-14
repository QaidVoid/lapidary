//! Movies/TV tracker plugin: imports popular movies and shows from TMDB with
//! their cast as first-class person and character entities. Proves the plugin
//! contract natively in Rust.
//!
//! Sync is a full reimport each pass: pages of popular movies and shows, plus
//! per-title credits. Page progress is checkpointed for crash resume and the
//! cursor is cleared at the end so every completed pass counts as a full sync.
//! Episode entities are declared in the manifest but not imported yet;
//! show progress is tracked positionally via the progress primitive.

use async_trait::async_trait;
use lapidary_plugin_api::manifest::*;
use lapidary_plugin_api::sync::{HttpRequest, SyncCtx, SyncError};
use lapidary_plugin_api::{EntityIn, SearchDoc, Tracker};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The movies/TV tracker.
pub struct MoviesPlugin;

const DEFAULT_BASE_URL: &str = "https://api.themoviedb.org/3";
const CAST_LIMIT: usize = 10;

fn text_field(id: &str, search: SearchWeight) -> Field {
    Field { id: id.into(), field_type: FieldType::Text, facet: false, sort: false, search }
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
        text_field("poster", SearchWeight::None),
    ]
}

fn viewing_state() -> StateConfig {
    StateConfig {
        status: vec![
            "plan-to-watch".into(),
            "watching".into(),
            "completed".into(),
            "dropped".into(),
        ],
        rating: Some((1, 10)),
        progress: true,
        notes: true,
        tags: true,
        custom: vec![],
    }
}

#[async_trait]
impl Tracker for MoviesPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "movies".into(),
            name: "Movies & TV".into(),
            kinds: vec![
                Kind { id: "movie".into(), fields: media_fields(), state: viewing_state() },
                Kind { id: "show".into(), fields: media_fields(), state: viewing_state() },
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
                    ],
                    state: StateConfig { notes: true, tags: true, ..Default::default() },
                },
                Kind {
                    id: "person".into(),
                    fields: vec![text_field("name", SearchWeight::High)],
                    state: StateConfig { tags: true, notes: true, ..Default::default() },
                },
                Kind {
                    id: "character".into(),
                    fields: vec![text_field("name", SearchWeight::High)],
                    state: StateConfig { tags: true, notes: true, ..Default::default() },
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
                    id: "base_url".into(),
                    field_type: FieldType::Text,
                    secret: false,
                    required: false,
                },
            ],
        }
    }

    async fn sync(&self, ctx: &mut dyn SyncCtx) -> Result<(), SyncError> {
        let config = ctx.config();
        let api_key = config["api_key"]
            .as_str()
            .ok_or_else(|| SyncError("missing api_key".into()))?
            .to_owned();
        let base = config["base_url"].as_str().unwrap_or(DEFAULT_BASE_URL).to_owned();
        let pages = config["pages"].as_i64().unwrap_or(1).clamp(1, 20);

        let movie_genres = fetch_genres(ctx, &base, &api_key, "movie").await?;
        let tv_genres = fetch_genres(ctx, &base, &api_key, "tv").await?;

        // Resume: {"phase": "movie"|"tv", "page": N} points at the next page.
        let cursor = ctx.cursor().unwrap_or(Value::Null);
        let (start_phase, start_page) = match (cursor["phase"].as_str(), cursor["page"].as_i64()) {
            (Some(phase), Some(page)) => (phase.to_owned(), page),
            _ => ("movie".to_owned(), 1),
        };

        if start_phase == "movie" {
            for page in start_page..=pages {
                sync_media_page(ctx, &base, &api_key, "movie", page, &movie_genres).await?;
                ctx.checkpoint(json!({ "phase": "movie", "page": page + 1 })).await?;
            }
        }
        let tv_start = if start_phase == "tv" { start_page } else { 1 };
        for page in tv_start..=pages {
            sync_media_page(ctx, &base, &api_key, "tv", page, &tv_genres).await?;
            ctx.checkpoint(json!({ "phase": "tv", "page": page + 1 })).await?;
        }

        // Completed full pass: clear the cursor so the next run is full too.
        ctx.checkpoint(Value::Null).await?;
        Ok(())
    }
}

async fn get_json(
    ctx: &mut dyn SyncCtx,
    url: String,
) -> Result<Value, SyncError> {
    let response = ctx
        .http(HttpRequest { method: "GET".into(), url: url.clone(), headers: vec![], body: None })
        .await?;
    if response.status != 200 {
        return Err(SyncError(format!("TMDB {url} returned {}", response.status)));
    }
    serde_json::from_str(&response.body).map_err(|e| SyncError(format!("bad JSON from {url}: {e}")))
}

async fn fetch_genres(
    ctx: &mut dyn SyncCtx,
    base: &str,
    api_key: &str,
    media: &str,
) -> Result<HashMap<i64, String>, SyncError> {
    let body = get_json(ctx, format!("{base}/genre/{media}/list?api_key={api_key}")).await?;
    let mut map = HashMap::new();
    for genre in body["genres"].as_array().into_iter().flatten() {
        if let (Some(id), Some(name)) = (genre["id"].as_i64(), genre["name"].as_str()) {
            map.insert(id, name.to_owned());
        }
    }
    Ok(map)
}

async fn sync_media_page(
    ctx: &mut dyn SyncCtx,
    base: &str,
    api_key: &str,
    media: &str,
    page: i64,
    genres: &HashMap<i64, String>,
) -> Result<(), SyncError> {
    let body =
        get_json(ctx, format!("{base}/{media}/popular?api_key={api_key}&page={page}")).await?;
    let items = body["results"].as_array().cloned().unwrap_or_default();
    for item in items {
        let Some(tmdb_id) = item["id"].as_i64() else { continue };
        let kind = if media == "movie" { "movie" } else { "show" };
        let external_id = format!("tmdb:{media}:{tmdb_id}");

        let title = item[if media == "movie" { "title" } else { "name" }]
            .as_str()
            .unwrap_or("(untitled)")
            .to_owned();
        let date = item[if media == "movie" { "release_date" } else { "first_air_date" }]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let year = date.get(0..4).and_then(|y| y.parse::<i64>().ok());
        let genre_names: Vec<String> = item["genre_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_i64())
            .filter_map(|id| genres.get(&id).cloned())
            .collect();

        ctx.upsert(EntityIn {
            kind: kind.into(),
            external_id: external_id.clone(),
            fields: json!({
                "title": title,
                "synopsis": item["overview"].as_str().unwrap_or(""),
                "year": year,
                "genres": genre_names,
                "release_date": date,
                "poster": item["poster_path"].as_str().unwrap_or(""),
            }),
            search: SearchDoc::default(),
        })
        .await?;

        sync_credits(ctx, base, api_key, media, tmdb_id, &external_id).await?;
    }
    Ok(())
}

async fn sync_credits(
    ctx: &mut dyn SyncCtx,
    base: &str,
    api_key: &str,
    media: &str,
    tmdb_id: i64,
    media_external_id: &str,
) -> Result<(), SyncError> {
    let (url, appears_in) = if media == "movie" {
        (format!("{base}/movie/{tmdb_id}/credits?api_key={api_key}"), "appears-in")
    } else {
        (format!("{base}/tv/{tmdb_id}/aggregate_credits?api_key={api_key}"), "appears-in-show")
    };
    let body = get_json(ctx, url).await?;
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
            fields: json!({ "name": person_name }),
            search: SearchDoc::default(),
        })
        .await?;
        ctx.upsert(EntityIn {
            kind: "character".into(),
            external_id: character_external.clone(),
            fields: json!({ "name": character }),
            search: SearchDoc::default(),
        })
        .await?;
        ctx.link(&character_external, appears_in, media_external_id).await?;
        ctx.link(&character_external, "played-by", &person_external).await?;
    }
    Ok(())
}
