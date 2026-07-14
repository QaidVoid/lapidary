<script>
  import { untrack } from 'svelte'
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { manifests, instances } = $props()

  let q = $state('')
  let response = $state(null)
  let selectedStatus = $state('')
  let statusItems = $state(null)
  let error = $state('')

  // Every status any manifest declares, in declaration order.
  const statuses = $derived(
    [...new Set(manifests.flatMap((m) => m.kinds.flatMap((k) => k.state.status)))]
  )
  const defaultStatus = $derived(
    statuses.find((s) => /^(watch|read|play)/.test(s)) ?? statuses[0] ?? ''
  )

  async function search() {
    error = ''
    try {
      response = q ? await api.search({ q }) : null
    } catch (e) {
      error = e.message
    }
  }

  async function loadStatus(status) {
    selectedStatus = status
    statusItems = null
    if (!status) return
    try {
      statusItems = (await api.search({ state: { status } })).items
    } catch (e) {
      error = e.message
    }
  }

  $effect(() => {
    const status = defaultStatus
    untrack(() => {
      if (!selectedStatus && status) loadStatus(status)
    })
  })
</script>

<form class="searchbar" onsubmit={(e) => { e.preventDefault(); search() }}>
  <input placeholder="Search everything..." bind:value={q} />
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
  {#if statuses.length > 0}
    <nav class="tabs">
      {#each statuses as status (status)}
        <button class:active={selectedStatus === status} onclick={() => loadStatus(status)}>
          {status}
        </button>
      {/each}
    </nav>
    {#if statusItems}
      <Results items={statusItems} total={statusItems.length} {manifests} {instances} />
    {/if}
  {/if}
{/if}
