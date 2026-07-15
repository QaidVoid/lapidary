<script>
  import { api, imageOf, titleOf } from './api.js'
  import { toast } from './toast.svelte.js'

  let { items = [], total = 0, manifests = [], instances = [], showKind = true } = $props()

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

  async function quickStatus(event, hit) {
    const status = event.target.value
    if (!status) return
    const previous = hit.status
    hit.status = status
    try {
      await api.setState(hit.id, { status })
      toast(`${titleOf(hit.fields)}: ${status}`)
    } catch (e) {
      hit.status = previous
      toast(e.message, 'error')
    }
  }

  function swallow(event) {
    event.preventDefault()
    event.stopPropagation()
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
      <a class="card" href={`#/e/${hit.id}`}>
        <div class="card-media">
          {#if image}
            <img src={image} alt={titleOf(hit.fields)} loading="lazy" />
          {:else}
            <div class="placeholder">{titleOf(hit.fields).slice(0, 1)}</div>
          {/if}
          {#if hit.status}
            <span class="ribbon">{hit.status}</span>
          {/if}
          {#if hit.progress}
            <span class="ribbon progress">{progressLabel(hit.progress)}</span>
          {/if}
          {#if statuses.length > 0}
            <select
              class="quick-status"
              aria-label="set status"
              value={hit.status ?? ''}
              onclick={swallow}
              onchange={(e) => quickStatus(e, hit)}
            >
              <option value="" disabled>{hit.status ? 'move to...' : '+ track'}</option>
              {#each statuses as value (value)}
                <option {value}>{value}</option>
              {/each}
            </select>
          {/if}
        </div>
        <div class="body">
          {#if showKind}
            <span class="kind">{hit.kind}</span>
          {/if}
          <div class="title">{titleOf(hit.fields)}</div>
          <div class="snippet">
            {[hit.fields.year, hit.fields.rating ? `★ ${hit.fields.rating}` : null]
              .filter(Boolean)
              .join(' · ') || (hit.fields.repo ?? '')}
          </div>
        </div>
      </a>
    {/each}
  </div>
{/if}
