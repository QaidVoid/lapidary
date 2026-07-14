<script>
  import { titleOf } from './api.js'

  let { items = [], total = 0 } = $props()
</script>

<div class="results">
  {#if items.length === 0}
    <p class="muted">No results.</p>
  {:else}
    <p class="muted">{total} result{total === 1 ? '' : 's'}</p>
    {#each items as hit (hit.id)}
      <a class="hit" href={`#/e/${hit.id}`}>
        <span class="kind">{hit.kind}</span>
        <div>{titleOf(hit.fields)}</div>
        {#if hit.fields.synopsis || hit.fields.body}
          <div class="snippet">{(hit.fields.synopsis ?? hit.fields.body).slice(0, 140)}</div>
        {/if}
      </a>
    {/each}
  {/if}
</div>
