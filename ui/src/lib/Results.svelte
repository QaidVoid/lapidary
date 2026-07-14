<script>
  import { imageOf, titleOf } from './api.js'

  let { items = [], total = 0, manifests = [], instances = [], showKind = true } = $props()

  function progressLabel(progress) {
    if (progress == null) return ''
    if (typeof progress !== 'object') return String(progress)
    if (progress.season != null && progress.episode != null) {
      return `S${progress.season} E${progress.episode}`
    }
    return Object.entries(progress).map(([k, v]) => `${k} ${v}`).join(', ')
  }
</script>

{#if items.length === 0}
  <p class="muted">No results.</p>
{:else}
  <p class="muted">{total} result{total === 1 ? '' : 's'}</p>
  <div class="cards">
    {#each items as hit (hit.id)}
      {@const image = imageOf(hit, manifests, instances)}
      <a class="card" href={`#/e/${hit.id}`}>
        {#if image}
          <img src={image} alt={titleOf(hit.fields)} loading="lazy" />
        {:else}
          <div class="placeholder">{titleOf(hit.fields).slice(0, 1)}</div>
        {/if}
        <div class="body">
          {#if showKind}
            <span class="kind">{hit.kind}</span>
          {/if}
          <div class="title">{titleOf(hit.fields)}</div>
          {#if hit.fields.year || hit.fields.repo}
            <div class="snippet">{hit.fields.year ?? hit.fields.repo}</div>
          {/if}
          {#if hit.status}
            <div class="badges">
              <span class="badge">{hit.status}</span>
              {#if hit.progress}
                <span class="badge">{progressLabel(hit.progress)}</span>
              {/if}
            </div>
          {/if}
        </div>
      </a>
    {/each}
  </div>
{/if}
