<script>
  import { untrack } from 'svelte'
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { instance, manifest, manifests, instances } = $props()

  let q = $state('')
  let tab = $state('__main')
  let activeFacets = $state({}) // field -> [values]
  let response = $state(null)
  let candidates = $state(null)
  let importing = $state('')
  let error = $state('')
  let showFilters = $state(false)
  let rows = $state([])
  let sortField = $state('')
  let sortDesc = $state(true)
  let expandedFacets = $state({})
  let facetsOpen = $state(false)
  let debounce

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
  const sortFields = $derived(
    manifest.kinds.flatMap((k) => k.fields.filter((f) => f.sort).map((f) => f.id))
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
  const offerLookup = $derived(
    manifest.lookup && q && response && response.total < 3
  )
  const hasFacets = $derived(
    !!response && Object.values(response.facets).some((c) => c.length > 0)
  )

  function kindParams() {
    if (tab === '__main') return { kinds: primaryKinds, filters: [] }
    if (tab.startsWith('view:')) {
      const view = manifest.views.find((v) => `view:${v.id}` === tab)
      return {
        kinds: view.kinds.length > 0 ? view.kinds : primaryKinds,
        filters: Array.isArray(view.filters) ? view.filters : [],
      }
    }
    return { kind: tab, filters: [] }
  }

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

  let loadingMore = $state(false)

  function buildRequest(offset) {
    // Multi-select facets: OR within a field, AND across fields.
    const facetFilters = Object.entries(activeFacets).map(([field, values]) => {
      const type = filterableFields.find((f) => f.id === field)?.type
      const typed = type === 'number' ? values.map(Number) : values
      return { field, op: 'in', value: typed }
    })
    const built = rowFilters()
    const scope = kindParams()
    return {
      q: q || null,
      instance_id: instance.id,
      kind: scope.kind ?? null,
      kinds: scope.kinds ?? [],
      filters: [...scope.filters, ...facetFilters, ...built.all],
      any_filters: built.any,
      facets: facetFields,
      sort: sortField ? { field: sortField, desc: sortDesc } : null,
      offset,
    }
  }

  async function search() {
    error = ''
    candidates = null
    try {
      response = await api.search(buildRequest(0))
    } catch (e) {
      error = e.message
    }
  }

  async function loadMore() {
    loadingMore = true
    try {
      const page = await api.search(buildRequest(response.items.length))
      response = { ...response, items: [...response.items, ...page.items] }
    } catch (e) {
      error = e.message
    } finally {
      loadingMore = false
    }
  }

  function selectTab(next) {
    tab = next
    search()
  }

  function toggleFacet(field, value) {
    const current = activeFacets[field] ?? []
    const next = current.includes(value)
      ? current.filter((v) => v !== value)
      : [...current, value]
    if (next.length === 0) {
      const { [field]: _, ...rest } = activeFacets
      activeFacets = rest
    } else {
      activeFacets = { ...activeFacets, [field]: next }
    }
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

  function queueSearch() {
    clearTimeout(debounce)
    debounce = setTimeout(search, 300)
  }

  // Re-track only the instance: the reset writes state that search() reads.
  $effect(() => {
    instance.id
    untrack(() => {
      activeFacets = {}
      q = ''
      tab = '__main'
      rows = []
      sortField = ''
      candidates = null
      search()
    })
  })
</script>

<h2>{instance.name} <span class="muted">({manifest.name})</span></h2>

<form class="searchbar" onsubmit={(e) => { e.preventDefault(); search() }}>
  <input placeholder="Search {manifest.name}..." bind:value={q} oninput={queueSearch} />
  {#if sortFields.length > 0}
    <select aria-label="sort" bind:value={sortField} onchange={search}>
      <option value="">newest</option>
      {#each sortFields as field (field)}
        <option value={field}>{field.replaceAll('_', ' ')}</option>
      {/each}
    </select>
    {#if sortField}
      <button type="button" onclick={() => { sortDesc = !sortDesc; search() }}>
        {sortDesc ? '↓' : '↑'}
      </button>
    {/if}
  {/if}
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
  {#each manifest.views ?? [] as view (view.id)}
    <button class:active={tab === `view:${view.id}`} onclick={() => selectTab(`view:${view.id}`)}>
      {view.name}
    </button>
  {/each}
  {#each supportingKinds as k (k)}
    <button class:active={tab === k} onclick={() => selectTab(k)}>{k}</button>
  {/each}
  <button class:active={showFilters} onclick={() => (showFilters = !showFilters)}>
    filters{rows.length ? ` (${rows.length})` : ''}
  </button>
  {#if hasFacets}
    <button class="facet-toggle" class:active={facetsOpen} onclick={() => (facetsOpen = !facetsOpen)}>
      refine
    </button>
  {/if}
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

{#snippet facetList()}
  {#each Object.entries(response?.facets ?? {}) as [field, counts] (field)}
    {#if counts.length > 0}
      {@const shown = expandedFacets[field] ? counts : counts.slice(0, 8)}
      <h3>{field.replaceAll('_', ' ')}</h3>
      {#each shown as facet (facet.value)}
        {@const selected = activeFacets[field]?.includes(facet.value)}
        <button class:active={selected} onclick={() => toggleFacet(field, facet.value)}>
          <span>{selected ? '✓ ' : ''}{facet.value}</span>
          <span class="count">{facet.count}</span>
        </button>
      {/each}
      {#if counts.length > 8}
        <button class="more" onclick={() => (expandedFacets[field] = !expandedFacets[field])}>
          {expandedFacets[field] ? 'show less' : `+${counts.length - 8} more`}
        </button>
      {/if}
    {/if}
  {/each}
{/snippet}

<div class="layout" class:no-facets={!hasFacets}>
  {#if hasFacets}
    <aside class="facets" class:open={facetsOpen}>
      {@render facetList()}
    </aside>
  {/if}
  <section>
    {#if response}
      <Results
        items={response.items}
        total={response.total}
        {manifests}
        {instances}
        showKind={tab === '__main' || tab.startsWith('view:')}
      />
      {#if response.items.length < response.total}
        <p>
          <button onclick={loadMore} disabled={loadingMore}>
            {loadingMore ? 'Loading...' : `Load more (${response.items.length} of ${response.total})`}
          </button>
        </p>
      {/if}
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
