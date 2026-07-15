<script>
  import { api, imageOf, titleOf } from './api.js'
  import { toast } from './toast.svelte.js'

  let { items = [], total = 0, manifests = [], instances = [], showKind = true } = $props()

  let menuFor = $state(null)

  function statusesFor(hit) {
    const instance = instances.find((i) => i.id === hit.instance_id)
    const manifest = manifests.find((m) => m.id === instance?.plugin_id)
    return manifest?.kinds.find((k) => k.id === hit.kind)?.state.status ?? []
  }

  function progressLabel(progress) {
    if (progress && typeof progress === 'object' && 'season' in progress) {
      return `S${progress.season} E${progress.episode}`
    }
    return `at ${progress}`
  }

  /// Approximate completion for season-episode progress, when the entity
  /// declares its extent.
  function progressPct(hit) {
    const p = hit.progress
    if (!p || typeof p !== 'object' || !('season' in p)) return null
    const seasons = hit.fields.seasons
    const eps = hit.fields.episodes
    if (!seasons || !eps) return null
    const perSeason = eps / seasons
    const index = (p.season - 1) * perSeason + p.episode
    return Math.max(2, Math.min(100, Math.round((index / eps) * 100)))
  }

  function swallow(event) {
    event.preventDefault()
    event.stopPropagation()
  }

  function toggleMenu(event, hit) {
    swallow(event)
    menuFor = menuFor === hit.id ? null : hit.id
  }

  async function setQuick(event, hit, status) {
    swallow(event)
    menuFor = null
    const previous = hit.status
    hit.status = status || null
    try {
      await api.setState(hit.id, { status })
      toast(status ? `${titleOf(hit.fields)}: ${status}` : `${titleOf(hit.fields)}: untracked`)
    } catch (e) {
      hit.status = previous
      toast(e.message, 'error')
    }
  }
</script>

{#if items.length === 0}
  <p class="muted">No results.</p>
{:else}
  <p class="muted">{total} result{total === 1 ? '' : 's'}</p>
  <div class="cards">
    {#each items as hit (hit.id)}
      {@const image = imageOf(hit, manifests, instances)}
      {@const statuses = statusesFor(hit)}
      {@const pct = progressPct(hit)}
      <a class="card" href={`#/e/${hit.id}`} onmouseleave={() => (menuFor = null)}>
        <div class="card-media">
          {#if image}
            <img src={image} alt={titleOf(hit.fields)} loading="lazy" />
          {:else}
            <div class="placeholder">{titleOf(hit.fields).slice(0, 1)}</div>
          {/if}
          {#if hit.status}
            <span class="ribbon">{hit.status}</span>
          {/if}
          {#if hit.progress && pct === null}
            <span class="ribbon progress">{progressLabel(hit.progress)}</span>
          {/if}
          {#if statuses.length > 0}
            <button
              class="quick-btn"
              aria-label="set status"
              onclick={(e) => toggleMenu(e, hit)}
            >
              {hit.status ? '✓' : '+'}
            </button>
            {#if menuFor === hit.id}
              <div class="quick-menu">
                {#each statuses as value (value)}
                  <button
                    class:active={hit.status === value}
                    onclick={(e) => setQuick(e, hit, value)}
                  >
                    {value.replaceAll('-', ' ')}
                  </button>
                {/each}
                {#if hit.status}
                  <button class="clear" onclick={(e) => setQuick(e, hit, '')}>untrack</button>
                {/if}
              </div>
            {/if}
          {/if}
          {#if pct !== null}
            <span class="progress-track" title={progressLabel(hit.progress)}>
              <span class="progress-fill" style={`width: ${pct}%`}></span>
            </span>
          {/if}
        </div>
        <div class="body">
          {#if showKind}
            <span class="kind">{hit.kind}</span>
          {/if}
          <div class="title">{titleOf(hit.fields)}</div>
          <div class="snippet">
            {[
              hit.fields.year,
              hit.fields.rating ? `★ ${hit.fields.rating}` : null,
              pct !== null ? progressLabel(hit.progress) : null,
            ]
              .filter(Boolean)
              .join(' · ') || (hit.fields.repo ?? '')}
          </div>
        </div>
      </a>
    {/each}
  </div>
{/if}
