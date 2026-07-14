<script>
  import { api } from './api.js'
  import Results from './Results.svelte'

  let { manifests, instances } = $props()

  let q = $state('')
  let response = $state(null)
  let inProgress = $state(null)
  let error = $state('')

  async function search() {
    error = ''
    try {
      response = q ? await api.search({ q }) : null
    } catch (e) {
      error = e.message
    }
  }

  // Dashboard: everything currently in progress, across all trackers, using
  // whatever each manifest calls its "active" status.
  const activeStatuses = $derived(
    [...new Set(
      manifests
        .flatMap((m) => m.kinds.flatMap((k) => k.state.status))
        .filter((s) => s.startsWith('watch') || s.startsWith('read') || s.startsWith('play'))
    )]
  )

  $effect(() => {
    if (activeStatuses.length === 0) return
    Promise.all(activeStatuses.map((status) => api.search({ state: { status } })))
      .then((responses) => {
        inProgress = responses.flatMap((r) => r.items)
      })
      .catch((e) => (error = e.message))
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
      No tracker instances yet. Create one via
      <code>POST /api/instances</code> and trigger a sync.
    </p>
  {/if}
  {#if inProgress?.length > 0}
    <h2>In progress</h2>
    <Results items={inProgress} total={inProgress.length} {manifests} {instances} />
  {/if}
{/if}
