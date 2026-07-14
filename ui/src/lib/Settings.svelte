<script>
  import { api } from './api.js'

  let { manifests, instances, onchange } = $props()

  let editing = $state(null) // { pluginId, name, values, isNew }
  let runs = $state({})
  let syncing = $state('')
  let error = $state('')
  let notice = $state('')

  async function loadRuns() {
    const out = {}
    for (const instance of instances) {
      try {
        out[instance.id] = (await api.runs(instance.id))[0] ?? null
      } catch {
        out[instance.id] = null
      }
    }
    runs = out
  }

  $effect(() => {
    instances
    loadRuns()
  })

  function configFields(pluginId) {
    return manifests.find((m) => m.id === pluginId)?.config ?? []
  }

  function startNew(pluginId) {
    editing = { pluginId, name: '', values: {}, isNew: true }
    notice = ''
  }

  function startEdit(instance) {
    editing = {
      pluginId: instance.plugin_id,
      name: instance.name,
      values: { ...instance.config },
      isNew: false,
    }
    notice = ''
  }

  async function save() {
    error = ''
    const fields = configFields(editing.pluginId)
    const config = {}
    for (const field of fields) {
      let value = editing.values[field.id]
      if (value === undefined || value === '' || value === null) continue
      if (field.type === 'number') value = Number(value)
      if (field.type === 'textlist' && typeof value === 'string') {
        value = value.split(',').map((v) => v.trim()).filter(Boolean)
      }
      config[field.id] = value
    }
    try {
      await api.createInstance({ plugin_id: editing.pluginId, name: editing.name, config })
      notice = `Saved ${editing.name}`
      editing = null
      onchange?.()
    } catch (e) {
      error = e.message
    }
  }

  async function sync(instance) {
    error = ''
    notice = ''
    syncing = instance.id
    const before = runs[instance.id]?.id
    try {
      await api.triggerSync(instance.id)
      notice = `Syncing ${instance.name}...`
      await watchRun(instance, before)
    } catch (e) {
      error = e.message
    } finally {
      syncing = ''
    }
  }

  /// Follows the triggered run to completion and reports its outcome.
  async function watchRun(instance, previousRunId) {
    const startedAt = Date.now()
    while (Date.now() - startedAt < 10 * 60_000) {
      await new Promise((r) => setTimeout(r, 2000))
      let latest
      try {
        latest = (await api.runs(instance.id))[0]
      } catch {
        continue
      }
      runs = { ...runs, [instance.id]: latest }
      if (!latest || latest.id === previousRunId || latest.status === 'running') {
        continue
      }
      if (latest.status === 'failed') {
        notice = ''
        error = `Sync of ${instance.name} failed: ${latest.error}`
      } else {
        notice = `Synced ${instance.name}: ${latest.entities_upserted} entities, ` +
          `${latest.edges_linked} links.`
      }
      return
    }
    notice = `Sync of ${instance.name} is still running; check back later.`
  }

  function runSummary(run) {
    if (!run) return 'never synced'
    const when = new Date(run.started_at).toLocaleString()
    if (run.status === 'running') return `sync running (started ${when})`
    if (run.status === 'failed') return `last sync failed: ${run.error}`
    return `synced ${when}: ${run.entities_upserted} entities`
  }
</script>

<h2>Settings</h2>
{#if notice}<p class="notice">{notice}</p>{/if}
{#if error}<p class="error">{error}</p>{/if}

<section class="settings-block">
  <h3>Instances</h3>
  {#if instances.length === 0}
    <p class="muted">None yet. Create one below.</p>
  {/if}
  {#each instances as instance (instance.id)}
    <div class="instance">
      <div>
        <strong>{instance.name}</strong>
        <span class="muted">· {instance.plugin_id}</span>
        <div class="muted small" class:error={runs[instance.id]?.status === 'failed'}>
          {runSummary(runs[instance.id])}
        </div>
      </div>
      <div class="actions">
        <button onclick={() => startEdit(instance)}>Configure</button>
        <button
          class="primary"
          disabled={syncing === instance.id}
          onclick={() => sync(instance)}
        >
          Sync now
        </button>
      </div>
    </div>
  {/each}
</section>

<section class="settings-block">
  <h3>Add a tracker</h3>
  <div class="actions">
    {#each manifests as manifest (manifest.id)}
      <button onclick={() => startNew(manifest.id)}>+ {manifest.name}</button>
    {/each}
  </div>
</section>

{#if editing}
  <section class="settings-block form">
    <h3>{editing.isNew ? 'New' : 'Configure'} {editing.pluginId} instance</h3>
    <div class="row">
      <label for="cfg-name">name</label>
      <input id="cfg-name" bind:value={editing.name} disabled={!editing.isNew} />
    </div>
    {#each configFields(editing.pluginId) as field (field.id)}
      <div class="row">
        <label for={`cfg-${field.id}`}>
          {field.id}{field.required ? ' *' : ''}
        </label>
        {#if field.secret}
          <input
            id={`cfg-${field.id}`}
            type="password"
            placeholder={editing.isNew ? '' : 'leave blank to keep current'}
            bind:value={editing.values[field.id]}
          />
        {:else if field.type === 'number'}
          <input id={`cfg-${field.id}`} type="number" bind:value={editing.values[field.id]} />
        {:else if field.type === 'textlist'}
          <input
            id={`cfg-${field.id}`}
            placeholder="comma, separated"
            value={Array.isArray(editing.values[field.id])
              ? editing.values[field.id].join(', ')
              : (editing.values[field.id] ?? '')}
            oninput={(e) => (editing.values[field.id] = e.target.value)}
          />
        {:else}
          <input id={`cfg-${field.id}`} bind:value={editing.values[field.id]} />
        {/if}
      </div>
    {/each}
    <div class="actions">
      <button class="primary" onclick={save} disabled={!editing.name}>Save</button>
      <button onclick={() => (editing = null)}>Cancel</button>
    </div>
  </section>
{/if}
