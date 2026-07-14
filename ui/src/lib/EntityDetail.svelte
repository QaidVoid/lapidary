<script>
  import { api, titleOf } from './api.js'
  import StateEditor from './StateEditor.svelte'

  let { entityId, manifests, instances } = $props()

  let detail = $state(null)
  let error = $state('')

  const stateConfig = $derived.by(() => {
    if (!detail) return null
    const instance = instances.find((i) => i.id === detail.entity.instance_id)
    const manifest = manifests.find((m) => m.id === instance?.plugin_id)
    return manifest?.kinds.find((k) => k.id === detail.entity.kind)?.state ?? null
  })

  async function load() {
    error = ''
    try {
      detail = await api.entity(entityId)
    } catch (e) {
      error = e.message
    }
  }

  $effect(() => {
    entityId
    load()
  })
</script>

{#if error}<p class="error">{error}</p>{/if}

{#if detail}
  <article class="detail">
    <h2>
      {titleOf(detail.entity.fields)}
      <span class="muted">· {detail.entity.kind}</span>
      {#if detail.entity.tombstoned_at}<span class="muted">· tombstoned</span>{/if}
    </h2>

    <dl>
      {#each Object.entries(detail.entity.fields) as [key, value] (key)}
        {#if value !== null && value !== ''}
          <dt>{key}</dt>
          <dd>{Array.isArray(value) ? value.join(', ') : value}</dd>
        {/if}
      {/each}
      <dt>external id</dt>
      <dd class="muted">{detail.entity.external_id}</dd>
    </dl>

    {#if stateConfig}
      {#key entityId}
        <StateEditor
          {entityId}
          {stateConfig}
          current={detail.state}
          tags={detail.tags}
          onchange={load}
        />
      {/key}
    {/if}

    {#if detail.related.length > 0}
      <section class="related">
        <h3>Related</h3>
        <div class="results">
          {#each detail.related as rel (`${rel.edge_kind}-${rel.id}`)}
            <a class="hit" href={`#/e/${rel.id}`}>
              <span class="kind">{rel.edge_kind} · {rel.kind}</span>
              <div>{titleOf(rel.fields)}</div>
            </a>
          {/each}
        </div>
      </section>
    {/if}
  </article>
{/if}
