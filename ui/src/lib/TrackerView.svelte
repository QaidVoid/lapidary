<script>
  import { untrack } from 'svelte'
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { instance, manifest } = $props()

  let q = $state('')
  let kind = $state('')
  let activeFacets = $state({})
  let response = $state(null)
  let error = $state('')

  const facetFields = $derived(
    manifest.kinds.flatMap((k) => k.fields.filter((f) => f.facet).map((f) => f.id))
      .filter((v, i, a) => a.indexOf(v) === i)
  )

  async function search() {
    error = ''
    const filters = Object.entries(activeFacets).map(([field, value]) => {
      const type = manifest.kinds.flatMap((k) => k.fields).find((f) => f.id === field)?.type
      const op = type === 'textlist' ? 'contains' : 'eq'
      const typed = type === 'number' ? Number(value) : value
      return { field, op, value: typed }
    })
    try {
      response = await api.search({
        q: q || null,
        instance_id: instance.id,
        kind: kind || null,
        filters,
        facets: facetFields,
      })
    } catch (e) {
      error = e.message
    }
  }

  function toggleFacet(field, value) {
    if (activeFacets[field] === value) {
      const { [field]: _, ...rest } = activeFacets
      activeFacets = rest
    } else {
      activeFacets = { ...activeFacets, [field]: value }
    }
    search()
  }

  // Re-track only the instance: the reset writes state that search() reads.
  $effect(() => {
    instance.id
    untrack(() => {
      activeFacets = {}
      q = ''
      search()
    })
  })
</script>

<h2>{instance.name} <span class="muted">({manifest.name})</span></h2>

<form class="searchbar" onsubmit={(e) => { e.preventDefault(); search() }}>
  <input placeholder="Search {manifest.name}..." bind:value={q} />
  <select bind:value={kind} onchange={search}>
    <option value="">all kinds</option>
    {#each manifest.kinds as k (k.id)}
      <option value={k.id}>{k.id}</option>
    {/each}
  </select>
  <button class="primary">Search</button>
</form>

{#if error}<p class="error">{error}</p>{/if}

<div class="layout">
  <aside class="facets">
    {#if response}
      {#each Object.entries(response.facets) as [field, counts] (field)}
        {#if counts.length > 0}
          <h3>{field}</h3>
          {#each counts as facet (facet.value)}
            <button
              class:active={activeFacets[field] === facet.value}
              onclick={() => toggleFacet(field, facet.value)}
            >
              <span>{facet.value}</span>
              <span class="count">{facet.count}</span>
            </button>
          {/each}
        {/if}
      {/each}
    {/if}
  </aside>
  <section>
    {#if response}
      <Results items={response.items} total={response.total} />
    {/if}
  </section>
</div>
