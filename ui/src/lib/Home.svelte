<script>
  import { untrack } from 'svelte'
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { manifests, instances } = $props()

  let q = $state('')
  let response = $state(null)
  let selectedStatus = $state('')
  let statusItems = $state(null)
  let continueItems = $state(null)
  let recentItems = $state(null)
  let stats = $state([])
  let error = $state('')
  let debounce

  // Statuses of primary kinds only: episode-level statuses (watched) would
  // flood the dashboard with per-episode cards.
  const statuses = $derived(
    [...new Set(
      manifests.flatMap((m) => {
        const primary = m.kinds.filter((k) => k.primary).map((k) => k.id)
        const kinds = primary.length > 0
          ? m.kinds.filter((k) => primary.includes(k.id))
          : m.kinds
        return kinds.flatMap((k) => k.state.status)
      })
    )]
  )
  const activeStatus = $derived(
    statuses.find((s) => /^(watch|read|play)/.test(s)) ?? statuses[0] ?? ''
  )
  const statusCounts = $derived.by(() => {
    const totals = {}
    for (const instance of stats) {
      for (const [status, count] of Object.entries(instance.statuses)) {
        totals[status] = (totals[status] ?? 0) + count
      }
    }
    return totals
  })

  async function search() {
    error = ''
    try {
      response = q ? await api.search({ q }) : null
    } catch (e) {
      error = e.message
    }
  }

  function queueSearch() {
    clearTimeout(debounce)
    debounce = setTimeout(search, 300)
  }

  async function loadStatus(status) {
    selectedStatus = status
    statusItems = null
    if (!status) return
    try {
      statusItems = (await api.search({ state: { status }, kinds: primaryKinds })).items
    } catch (e) {
      error = e.message
    }
  }

  // Titles only: recently-added should not drown in cast entities.
  const primaryKinds = $derived(
    [...new Set(
      manifests.flatMap((m) => {
        const primary = m.kinds.filter((k) => k.primary).map((k) => k.id)
        return primary.length > 0 ? primary : m.kinds.map((k) => k.id)
      })
    )]
  )

  async function loadDashboard() {
    try {
      stats = await api.stats()
      if (activeStatus) {
        continueItems = (
          await api.search({ state: { status: activeStatus }, kinds: primaryKinds, limit: 12 })
        ).items
      }
      recentItems = (await api.search({ kinds: primaryKinds, limit: 12 })).items
    } catch (e) {
      error = e.message
    }
  }

  $effect(() => {
    manifests.length
    untrack(loadDashboard)
  })
</script>

<form class="searchbar" onsubmit={(e) => { e.preventDefault(); search() }}>
  <input placeholder="Search everything..." bind:value={q} oninput={queueSearch} />
  <button class="primary">Search</button>
</form>

{#if error}<p class="error">{error}</p>{/if}

{#if response}
  <Results items={response.items} total={response.total} {manifests} {instances} />
{:else}
  {#if instances.length === 0}
    <p class="muted">
      No tracker instances yet. Head to <a href="#/settings">settings</a> to add one.
    </p>
  {/if}

  {#if continueItems?.length > 0}
    <h2>Continue {activeStatus}</h2>
    <Results items={continueItems} total={continueItems.length} {manifests} {instances} />
  {/if}

  {#if statuses.length > 0}
    <nav class="tabs">
      {#each statuses as status (status)}
        <button
          class:active={selectedStatus === status}
          onclick={() => loadStatus(selectedStatus === status ? '' : status)}
        >
          {status}{statusCounts[status] ? ` (${statusCounts[status]})` : ''}
        </button>
      {/each}
    </nav>
    {#if statusItems}
      <Results items={statusItems} total={statusItems.length} {manifests} {instances} />
    {/if}
  {/if}

  {#if !statusItems && recentItems?.length > 0}
    <h2>Recently added</h2>
    <Results items={recentItems} total={recentItems.length} {manifests} {instances} />
  {/if}

  {#if stats.length > 0}
    <section class="stats">
      {#each stats as instance (instance.instance_id)}
        <div class="stat-block">
          <h3>{instance.name}</h3>
          <div class="stat-line muted">
            {Object.entries(instance.kinds).map(([k, n]) => `${n} ${k}s`).join(' · ')}
          </div>
          {#if Object.keys(instance.statuses).length > 0}
            <div class="stat-line">
              {Object.entries(instance.statuses).map(([s, n]) => `${s}: ${n}`).join(' · ')}
            </div>
          {/if}
        </div>
      {/each}
    </section>
  {/if}
{/if}
