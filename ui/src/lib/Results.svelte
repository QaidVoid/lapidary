<script>
  import { imageOf, titleOf } from './api.js'

  let { items = [], total = 0, manifests = [], instances = [] } = $props()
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
          <span class="kind">{hit.kind}</span>
          <div class="title">{titleOf(hit.fields)}</div>
          {#if hit.fields.year || hit.fields.repo}
            <div class="snippet">{hit.fields.year ?? hit.fields.repo}</div>
          {/if}
        </div>
      </a>
    {/each}
  </div>
{/if}
