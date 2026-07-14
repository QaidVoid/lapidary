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
  let showFilters = $state(false)
  let rows = $state([])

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
  const filterableFields = $derived.by(() => {
    const seen = new Map()
    for (const kind of manifest.kinds) {
      for (const field of kind.fields) {
        if (field.facet && !seen.has(field.id)) seen.set(field.id, field.type)
      }
    }
    return [...seen.entries()].map(([id, type]) => ({ id, type }))
  })

  function opsFor(type) {
    if (type === 'textlist') return ['contains']
    if (type === 'number') return ['eq', 'ne', 'gt', 'gte', 'lt', 'lte']
    return ['eq', 'ne']
  }

  function addRow() {
    const first = filterableFields[0]
    rows = [...rows, { field: first?.id ?? '', op: opsFor(first?.type)[0], value: '', any: false }]
  }

  function removeRow(index) {
    rows = rows.toSpliced(index, 1)
    search()
  }

  function rowFilters() {
    const all = []
    const any = []
    for (const row of rows) {
      if (!row.field || row.value === '') continue
      const type = filterableFields.find((f) => f.id === row.field)?.type
      const value = type === 'number' ? Number(row.value) : row.value
      const filter = { field: row.field, op: row.op, value }
      ;(row.any ? any : all).push(filter)
    }
    return { all, any }
  }

  function friendly(message) {
    if (message.startsWith('502')) {
      return 'The source is unreachable. Check the instance base_url and that the upstream is up.'
    }
    return message
  }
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
    const facetFilters = Object.entries(activeFacets).map(([field, value]) => {
      const type = manifest.kinds.flatMap((k) => k.fields).find((f) => f.id === field)?.type
      const op = type === 'textlist' ? 'contains' : 'eq'
      const typed = type === 'number' ? Number(value) : value
      return { field, op, value: typed }
    })
    const built = rowFilters()
    try {
      response = await api.search({
        q: q || null,
        instance_id: instance.id,
        ...kindParams(),
        filters: [...facetFilters, ...built.all],
        any_filters: built.any,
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
  <button class:active={showFilters} onclick={() => (showFilters = !showFilters)}>
    filters{rows.length ? ` (${rows.length})` : ''}
  </button>
</nav>

{#if showFilters}
  <div class="filter-rows">
    {#each rows as row, index (index)}
      <div class="filter-row">
        <select
          bind:value={row.field}
          onchange={() => (row.op = opsFor(filterableFields.find((f) => f.id === row.field)?.type)[0])}
        >
          {#each filterableFields as field (field.id)}
            <option value={field.id}>{field.id}</option>
          {/each}
        </select>
        <select bind:value={row.op}>
          {#each opsFor(filterableFields.find((f) => f.id === row.field)?.type) as op (op)}
            <option value={op}>{op}</option>
          {/each}
        </select>
        <input placeholder="value" bind:value={row.value} onkeydown={(e) => e.key === 'Enter' && search()} />
        <label class="any-toggle">
          <input type="checkbox" bind:checked={row.any} /> or
        </label>
        <button onclick={() => removeRow(index)}>×</button>
      </div>
    {/each}
    <div>
      <button onclick={addRow}>+ add filter</button>
      {#if rows.length}
        <button class="primary" onclick={search}>Apply</button>
      {/if}
      <span class="muted small">rows marked "or" match any; the rest must all match</span>
    </div>
  </div>
{/if}

{#if error}
  <p class="error">
    {friendly(error)}
    {#if friendly(error) !== error}
      <details><summary>details</summary><span class="small">{error}</span></details>
    {/if}
  </p>
{/if}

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
