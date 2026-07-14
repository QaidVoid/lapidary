<script>
  import { untrack } from 'svelte'
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { instance, manifest, manifests, instances } = $props()

  let q = $state('')
  let tab = $state('__main')
  let activeFacets = $state({})
  let response = $state(null)
  let candidates = $state(null)
  let importing = $state('')
  let error = $state('')

  const primaryKinds = $derived.by(() => {
    const primary = manifest.kinds.filter((k) => k.primary).map((k) => k.id)
    return primary.length > 0 ? primary : manifest.kinds.map((k) => k.id)
  })
  const supportingKinds = $derived(
    manifest.kinds.map((k) => k.id).filter((id) => !primaryKinds.includes(id))
  )
  const facetFields = $derived(
    manifest.kinds.flatMap((k) => k.fields.filter((f) => f.facet).map((f) => f.id))
      .filter((v, i, a) => a.indexOf(v) === i)
  )
  const offerLookup = $derived(
    manifest.lookup && q && response && response.total < 3
  )

  function kindParams() {
    if (tab === '__main') return { kinds: primaryKinds }
    if (tab === '__all') return {}
    return { kind: tab }
  }

  async function search() {
    error = ''
    candidates = null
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
        ...kindParams(),
        filters,
        facets: facetFields,
      })
    } catch (e) {
      error = e.message
    }
  }

  function selectTab(next) {
    tab = next
    search()
  }

  async function lookupSource() {
    error = ''
    try {
      candidates = await api.lookup(instance.id, q)
    } catch (e) {
      error = e.message
    }
  }

  async function importCandidate(reference) {
    error = ''
    importing = reference
    try {
      const entity = await api.importOne(instance.id, reference)
      window.location.hash = `#/e/${entity.id}`
    } catch (e) {
      error = e.message
    } finally {
      importing = ''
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
      tab = '__main'
      candidates = null
      search()
    })
  })
</script>

<h2>{instance.name} <span class="muted">({manifest.name})</span></h2>

<form class="searchbar" onsubmit={(e) => { e.preventDefault(); search() }}>
  <input placeholder="Search {manifest.name}..." bind:value={q} />
  <button class="primary">Search</button>
</form>

<nav class="tabs">
  <button class:active={tab === '__main'} onclick={() => selectTab('__main')}>
    {primaryKinds.length > 1 ? 'All' : primaryKinds[0]}
  </button>
  {#if primaryKinds.length > 1}
    {#each primaryKinds as k (k)}
      <button class:active={tab === k} onclick={() => selectTab(k)}>{k}</button>
    {/each}
  {/if}
  {#if supportingKinds.length > 0}
    <button class:active={tab === '__all'} onclick={() => selectTab('__all')}>everything</button>
  {/if}
</nav>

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
      <Results items={response.items} total={response.total} {manifests} {instances} />
    {/if}

    {#if offerLookup && !candidates}
      <p>
        <button class="primary" onclick={lookupSource}>
          Search the {manifest.name} source for "{q}"
        </button>
      </p>
    {/if}

    {#if candidates}
      <h3>From the source</h3>
      {#if candidates.length === 0}
        <p class="muted">The source found nothing either.</p>
      {/if}
      <div class="results">
        {#each candidates as candidate (candidate.reference)}
          <div class="hit candidate">
            <div>
              <span class="kind">{candidate.kind}</span>
              <div>{candidate.title}{candidate.subtitle ? ` (${candidate.subtitle})` : ''}</div>
            </div>
            <button
              class="primary"
              disabled={importing === candidate.reference}
              onclick={() => importCandidate(candidate.reference)}
            >
              {importing === candidate.reference ? 'Importing...' : 'Import'}
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>
