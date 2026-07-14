<script>
  import { api, imageOf, titleOf } from './api.js'
  import StateEditor from './StateEditor.svelte'

  let { entityId, manifests, instances } = $props()

  let detail = $state(null)
  let error = $state('')

  let filmography = $state(null)

  const meta = $derived.by(() => {
    if (!detail) return { stateConfig: null, imageFields: [], supporting: false, primaryKinds: [] }
    const instance = instances.find((i) => i.id === detail.entity.instance_id)
    const manifest = manifests.find((m) => m.id === instance?.plugin_id)
    const kind = manifest?.kinds.find((k) => k.id === detail.entity.kind)
    const declaredPrimary = manifest?.kinds.filter((k) => k.primary).map((k) => k.id) ?? []
    const primaryKinds =
      declaredPrimary.length > 0 ? declaredPrimary : (manifest?.kinds.map((k) => k.id) ?? [])
    return {
      stateConfig: kind?.state ?? null,
      imageFields: kind?.fields.filter((f) => f.type === 'image').map((f) => f.id) ?? [],
      supporting: kind ? !primaryKinds.includes(kind.id) : false,
      primaryKinds,
    }
  })

  // Supporting entities (people, characters) get an appears-in section of
  // the primary titles reachable within two hops.
  $effect(() => {
    if (!detail || !meta.supporting) {
      filmography = null
      return
    }
    api
      .search({
        instance_id: detail.entity.instance_id,
        kinds: meta.primaryKinds,
        related_to: detail.entity.id,
      })
      .then((r) => (filmography = r.items))
      .catch(() => (filmography = null))
  })

  const hero = $derived(
    detail ? meta.imageFields.map((f) => detail.entity.fields[f]).find(Boolean) : null
  )

  function isUrl(value) {
    return typeof value === 'string' && /^https?:\/\//.test(value)
  }

  const kindLabels = {
    person: 'People',
    character: 'Characters',
    movie: 'Movies',
    show: 'Shows',
    episode: 'Episodes',
    repo: 'Repositories',
    pr: 'Pull requests',
  }
  function labelFor(kind) {
    return kindLabels[kind] ?? kind.charAt(0).toUpperCase() + kind.slice(1) + 's'
  }

  // Related entities grouped by kind: "Characters", "People", ... instead of
  // one generic Related list.
  const relatedGroups = $derived.by(() => {
    if (!detail) return []
    const groups = new Map()
    for (const rel of detail.related) {
      if (!groups.has(rel.kind)) groups.set(rel.kind, [])
      groups.get(rel.kind).push(rel)
    }
    return [...groups.entries()].map(([kind, items]) => ({
      kind,
      label: labelFor(kind),
      items,
    }))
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
    <div class="hero">
      {#if hero}
        <img class="poster" src={hero} alt={titleOf(detail.entity.fields)} />
      {/if}
      <div>
        <h2>
          {titleOf(detail.entity.fields)}
          <span class="muted">· {detail.entity.kind}</span>
          {#if detail.entity.tombstoned_at}<span class="muted">· tombstoned</span>{/if}
        </h2>

        <dl>
          {#each Object.entries(detail.entity.fields) as [key, value] (key)}
            {#if value !== null && value !== '' && !meta.imageFields.includes(key)}
              <dt>{key}</dt>
              <dd>
                {#if isUrl(value)}
                  <a href={value} target="_blank" rel="noreferrer">{value}</a>
                {:else}
                  {Array.isArray(value) ? value.join(', ') : value}
                {/if}
              </dd>
            {/if}
          {/each}
          <dt>external id</dt>
          <dd class="muted">{detail.entity.external_id}</dd>
        </dl>
      </div>
    </div>

    {#if meta.stateConfig}
      {#key entityId}
        <StateEditor
          {entityId}
          stateConfig={meta.stateConfig}
          current={detail.state}
          tags={detail.tags}
          onchange={load}
        />
      {/key}
    {/if}

    {#if filmography?.length > 0}
      <section class="related">
        <h3>Appears in</h3>
        <div class="cards">
          {#each filmography as hit (hit.id)}
            {@const image = imageOf(hit, manifests, instances)}
            <a class="card" href={`#/e/${hit.id}`}>
              {#if image}
                <img src={image} alt={titleOf(hit.fields)} loading="lazy" />
              {:else}
                <div class="placeholder">{titleOf(hit.fields).slice(0, 1)}</div>
              {/if}
              <div class="body">
                <span class="kind">{hit.kind}</span>
                <div class="title">{titleOf(hit.fields)}</div>
              </div>
            </a>
          {/each}
        </div>
      </section>
    {/if}

    {#each relatedGroups as group (group.kind)}
      <section class="related">
        <h3>{group.label}</h3>
        <div class="cards">
          {#each group.items as rel (`${rel.edge_kind}-${rel.id}`)}
            {@const relImage = imageOf(
              { ...rel, instance_id: detail.entity.instance_id },
              manifests,
              instances
            )}
            <a class="card" href={`#/e/${rel.id}`}>
              {#if relImage}
                <img src={relImage} alt={titleOf(rel.fields)} loading="lazy" />
              {:else}
                <div class="placeholder">{titleOf(rel.fields).slice(0, 1)}</div>
              {/if}
              <div class="body">
                <div class="title">{titleOf(rel.fields)}</div>
                {#if rel.fields.year}
                  <div class="snippet">{rel.fields.year}</div>
                {/if}
              </div>
            </a>
          {/each}
        </div>
      </section>
    {/each}
  </article>
{/if}
