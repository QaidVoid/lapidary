<script>
  import { api, imageOf, titleOf } from './api.js'
  import { toast } from './toast.svelte.js'
  import StateEditor from './StateEditor.svelte'

  let { entityId, manifests, instances } = $props()

  let detail = $state(null)
  let error = $state('')
  let filmography = $state(null)
  let episodes = $state(null)
  let selectedSeason = $state(1)

  const meta = $derived.by(() => {
    if (!detail) return { stateConfig: null, kind: null, imageFields: [], supporting: false, primaryKinds: [] }
    const instance = instances.find((i) => i.id === detail.entity.instance_id)
    const manifest = manifests.find((m) => m.id === instance?.plugin_id)
    const kind = manifest?.kinds.find((k) => k.id === detail.entity.kind)
    const declaredPrimary = manifest?.kinds.filter((k) => k.primary).map((k) => k.id) ?? []
    const primaryKinds =
      declaredPrimary.length > 0 ? declaredPrimary : (manifest?.kinds.map((k) => k.id) ?? [])
    // A supporting kind carrying numeric season and episode fields is the
    // tracker's episode kind (documented plugin-UI convention).
    const episodeKind = manifest?.kinds.find(
      (k) =>
        !primaryKinds.includes(k.id) &&
        k.fields.some((f) => f.id === 'season' && f.type === 'number') &&
        k.fields.some((f) => f.id === 'episode' && f.type === 'number')
    )
    return {
      stateConfig: kind?.state ?? null,
      kind,
      imageFields: kind?.fields.filter((f) => f.type === 'image').map((f) => f.id) ?? [],
      supporting: kind ? !primaryKinds.includes(kind.id) : false,
      primaryKinds,
      episodeKindId: episodeKind?.id ?? null,
    }
  })

  const seasons = $derived(
    [...new Set((episodes ?? []).map((ep) => ep.fields.season))].sort((a, b) => a - b)
  )
  const seasonEpisodes = $derived(
    (episodes ?? [])
      .filter((ep) => ep.fields.season === selectedSeason)
      .sort((a, b) => a.fields.episode - b.fields.episode)
  )

  const fields = $derived(detail?.entity.fields ?? {})
  const poster = $derived(
    meta.imageFields.filter((f) => f !== 'backdrop').map((f) => fields[f]).find(Boolean)
  )
  const backdrop = $derived(fields.backdrop || null)
  const genres = $derived(Array.isArray(fields.genres) ? fields.genres : [])

  // The hero meta line: year, runtime or extent, community rating.
  const metaLine = $derived.by(() => {
    const parts = []
    if (fields.year) parts.push(String(fields.year))
    if (fields.runtime) parts.push(formatRuntime(fields.runtime))
    if (fields.seasons) {
      parts.push(`${fields.seasons} season${fields.seasons === 1 ? '' : 's'}`)
    }
    if (fields.episodes) parts.push(`${fields.episodes} eps`)
    if (fields.rating) parts.push(`★ ${fields.rating}`)
    return parts
  })

  // Everything the hero already shows stays out of the leftovers.
  const HERO_FIELDS = new Set([
    'title', 'name', 'synopsis', 'trailer', 'year', 'rating', 'runtime',
    'seasons', 'episodes', 'genres',
  ])
  const leftoverFields = $derived.by(() => {
    if (!meta.kind) return []
    return meta.kind.fields
      .filter((f) => f.type !== 'image' && !HERO_FIELDS.has(f.id))
      .map((f) => ({ id: f.id, label: f.id.replaceAll('_', ' '), value: fields[f.id] }))
      .filter((f) => f.value !== null && f.value !== undefined && f.value !== '')
  })

  const kindLabels = { person: 'People', character: 'Characters' }
  function labelFor(kind) {
    return kindLabels[kind] ?? kind.charAt(0).toUpperCase() + kind.slice(1) + 's'
  }

  const relatedGroups = $derived.by(() => {
    if (!detail) return []
    const groups = new Map()
    for (const rel of detail.related) {
      if (!groups.has(rel.kind)) groups.set(rel.kind, [])
      groups.get(rel.kind).push(rel)
    }
    return [...groups.entries()]
      .filter(([kind]) => kind !== meta.episodeKindId)
      // Supporting pages: filmography already shows the titles; drop dupes.
      .filter(([kind]) => !(meta.supporting && meta.primaryKinds.includes(kind)))
      .map(([kind, items]) => ({ kind, label: labelFor(kind), items }))
  })

  function formatRuntime(minutes) {
    const h = Math.floor(minutes / 60)
    const m = minutes % 60
    return h > 0 ? `${h}h ${m}m` : `${m}m`
  }

  function isUrl(value) {
    return typeof value === 'string' && /^https?:\/\//.test(value)
  }

  async function load() {
    error = ''
    try {
      detail = await api.entity(entityId)
    } catch (e) {
      error = e.message
    }
  }

  $effect(() => {
    entityId
    load()
  })

  const removable = $derived(
    !!detail && detail.entity.pinned && !detail.state && detail.tags.length === 0
  )

  async function removeImport() {
    if (!confirm(`Remove "${titleOf(fields)}" from the catalog?`)) return
    try {
      await api.deleteEntity(entityId)
      toast('Removed from catalog')
      window.location.hash = '#/'
    } catch (e) {
      toast(e.message, 'error')
    }
  }

  $effect(() => {
    if (!detail || meta.supporting || !meta.episodeKindId) {
      episodes = null
      return
    }
    api
      .search({
        instance_id: detail.entity.instance_id,
        kind: meta.episodeKindId,
        related_to: detail.entity.id,
        limit: 500,
      })
      .then((r) => {
        const firstLoad = episodes === null
        episodes = r.items.sort(
          (a, b) => a.fields.season - b.fields.season || a.fields.episode - b.fields.episode
        )
        // Only pick a season on first load; refetches must not yank the tab.
        if (firstLoad) {
          selectedSeason = detail.state?.progress?.season ?? episodes[0]?.fields.season ?? 1
        }
      })
      .catch(() => (episodes = null))
  })

  /// Episode checkmarks are the source of truth; show progress mirrors the
  /// furthest watched episode.
  async function toggleWatched(ep, watched) {
    const previous = ep.status
    ep.status = watched ? 'watched' : null
    try {
      await api.setState(ep.id, { status: watched ? 'watched' : '' })
      await syncShowProgress()
    } catch (e) {
      ep.status = previous
      toast(e.message, 'error')
    }
  }

  async function syncShowProgress() {
    let best = { season: 1, episode: 0 }
    for (const ep of episodes) {
      if (ep.status !== 'watched') continue
      const s = ep.fields.season
      const e = ep.fields.episode
      if (s > best.season || (s === best.season && e > best.episode)) best = { season: s, episode: e }
    }
    const patch = { progress: best }
    if (!detail.state?.status && meta.stateConfig?.status.includes('watching')) {
      patch.status = 'watching'
    }
    await api.setState(entityId, patch)
    load()
  }

  const seasonAllWatched = $derived(
    seasonEpisodes.length > 0 && seasonEpisodes.every((ep) => ep.status === 'watched')
  )

  /// Marks or clears every episode of the selected season, then re-derives
  /// the show position once.
  async function markSeason(watched) {
    for (const ep of seasonEpisodes) {
      if ((ep.status === 'watched') === watched) continue
      const previous = ep.status
      ep.status = watched ? 'watched' : null
      try {
        await api.setState(ep.id, { status: watched ? 'watched' : '' })
      } catch (e) {
        ep.status = previous
        toast(e.message, 'error')
        return
      }
    }
    await syncShowProgress()
    toast(`Season ${selectedSeason} ${watched ? 'watched' : 'cleared'}`)
  }

  function advance() {
    const next = episodes.find((ep) => ep.status !== 'watched')
    if (next) {
      selectedSeason = next.fields.season
      toggleWatched(next, true)
      toast(`Watched S${next.fields.season} E${next.fields.episode}`)
    } else {
      toast('All caught up')
    }
  }

  // Supporting entities (people, characters) get an appears-in section of
  // the primary titles reachable within two hops.
  $effect(() => {
    if (!detail || !meta.supporting) {
      filmography = null
      return
    }
    api
      .search({
        instance_id: detail.entity.instance_id,
        kinds: meta.primaryKinds,
        related_to: detail.entity.id,
      })
      .then((r) => (filmography = r.items))
      .catch(() => (filmography = null))
  })
</script>

{#if error}<p class="error">{error}</p>{/if}

{#if detail}
  <article class="detail">
    <div class="hero" style={backdrop ? `--backdrop: url('${backdrop}')` : ''}>
      <div class="hero-inner">
        {#if poster}
          <img class="poster" src={poster} alt={titleOf(fields)} />
        {/if}
        <div class="hero-body">
          <h2>
            {titleOf(fields)}
            {#if detail.entity.tombstoned_at}<span class="muted">· no longer upstream</span>{/if}
          </h2>
          {#if metaLine.length > 0}
            <p class="meta-line">{metaLine.join(' · ')}</p>
          {/if}
          {#if genres.length > 0}
            <p class="chips">
              {#each genres as genre (genre)}<span class="chip">{genre}</span>{/each}
            </p>
          {/if}
          {#if fields.synopsis}
            <p class="synopsis">{fields.synopsis}</p>
          {/if}
          {#if fields.trailer}
            <p>
              <a class="button-link" href={fields.trailer} target="_blank" rel="noreferrer">
                ▶ Watch trailer
              </a>
            </p>
          {/if}

          {#if meta.supporting}
            {#each relatedGroups as group (group.kind)}
              <p class="chips hero-chips">
                <span class="muted small">{group.label}</span>
                {#each group.items as rel (rel.id)}
                  <a class="chip" href={`#/e/${rel.id}`}>{titleOf(rel.fields)}</a>
                {/each}
              </p>
            {/each}
          {/if}

          {#if meta.stateConfig}
            {#key entityId}
              <StateEditor
                {entityId}
                stateConfig={meta.stateConfig}
                current={detail.state}
                tags={detail.tags}
                entityFields={fields}
                onchange={load}
                onAdvance={episodes?.length ? advance : null}
              />
            {/key}
          {/if}
        </div>
      </div>
    </div>

    {#if episodes?.length > 0}
      <section class="episodes">
        <h3>Episodes</h3>
        <nav class="tabs">
          {#each seasons as season (season)}
            <button class:active={selectedSeason === season} onclick={() => (selectedSeason = season)}>
              S{season}
            </button>
          {/each}
          <button class="ghost" onclick={() => markSeason(!seasonAllWatched)}>
            {seasonAllWatched ? 'unmark season' : 'mark season watched'}
          </button>
        </nav>
        <div class="episode-list">
          {#each seasonEpisodes as ep (ep.id)}
            <label class="episode-row">
              <input
                type="checkbox"
                checked={ep.status === 'watched'}
                onchange={(e) => toggleWatched(ep, e.target.checked)}
              />
              <span class="epnum muted">E{ep.fields.episode}</span>
              <a href={`#/e/${ep.id}`}>{ep.fields.title}</a>
              <span class="muted small">{ep.fields.air_date}</span>
            </label>
          {/each}
        </div>
      </section>
    {/if}

    {#if filmography?.length > 0}
      <section class="related">
        <h3>Appears in</h3>
        <div class="cards">
          {#each filmography as hit (hit.id)}
            {@const image = imageOf(hit, manifests, instances)}
            <a class="card" href={`#/e/${hit.id}`}>
              {#if image}
                <img src={image} alt={titleOf(hit.fields)} loading="lazy" />
              {:else}
                <div class="placeholder">{titleOf(hit.fields).slice(0, 1)}</div>
              {/if}
              <div class="body">
                <div class="title">{titleOf(hit.fields)}</div>
                {#if hit.fields.year}<div class="snippet">{hit.fields.year}</div>{/if}
              </div>
            </a>
          {/each}
        </div>
      </section>
    {/if}

    {#each meta.supporting ? [] : relatedGroups as group (group.kind)}
      <section class="related">
        <h3>{group.label}</h3>
        <div class="cards">
          {#each group.items as rel (`${rel.edge_kind}-${rel.id}`)}
            {@const relImage = imageOf(
              { ...rel, instance_id: detail.entity.instance_id },
              manifests,
              instances
            )}
            <a class="card" href={`#/e/${rel.id}`}>
              {#if relImage}
                <img src={relImage} alt={titleOf(rel.fields)} loading="lazy" />
              {:else}
                <div class="placeholder">{titleOf(rel.fields).slice(0, 1)}</div>
              {/if}
              <div class="body">
                <div class="title">{titleOf(rel.fields)}</div>
                {#if rel.fields.year}<div class="snippet">{rel.fields.year}</div>{/if}
              </div>
            </a>
          {/each}
        </div>
      </section>
    {/each}

    {#if leftoverFields.length > 0 || detail.entity.external_id}
      <details class="detail-extras">
        <summary>Details</summary>
        <dl>
          {#each leftoverFields as field (field.id)}
            <dt>{field.label}</dt>
            <dd>
              {#if isUrl(field.value)}
                <a href={field.value} target="_blank" rel="noreferrer">{field.value}</a>
              {:else}
                {Array.isArray(field.value) ? field.value.join(', ') : field.value}
              {/if}
            </dd>
          {/each}
          <dt>source id</dt>
          <dd class="muted">{detail.entity.external_id}</dd>
        </dl>
        {#if removable}
          <p><button class="danger" onclick={removeImport}>Remove this import</button></p>
        {/if}
      </details>
    {/if}
  </article>
{/if}
