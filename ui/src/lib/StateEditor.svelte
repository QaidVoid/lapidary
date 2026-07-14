<script>
  import { api } from './api.js'

  let { entityId, stateConfig, current, tags: initialTags, onchange } = $props()

  let status = $state(current?.status ?? '')
  let rating = $state(current?.rating ?? '')
  let progress = $state(current?.progress ? JSON.stringify(current.progress) : '')
  let notes = $state(current?.notes ?? '')
  let custom = $state({ ...(current?.custom ?? {}) })
  let tags = $state([...(initialTags ?? [])])
  let newTag = $state('')
  let error = $state('')
  let saved = $state(false)

  const hasAny = $derived(
    stateConfig.status.length > 0 || stateConfig.rating || stateConfig.progress ||
    stateConfig.notes || stateConfig.tags || stateConfig.custom.length > 0
  )

  async function save() {
    error = ''
    saved = false
    const body = {}
    if (status) body.status = status
    if (rating !== '') body.rating = Number(rating)
    if (notes) body.notes = notes
    if (progress) {
      try {
        body.progress = JSON.parse(progress)
      } catch {
        body.progress = progress
      }
    }
    if (Object.keys(custom).length > 0) body.custom = custom
    try {
      await api.setState(entityId, body)
      saved = true
      onchange?.()
    } catch (e) {
      error = e.message
    }
  }

  async function addTag() {
    if (!newTag) return
    try {
      await api.addTag(entityId, newTag)
      tags = [...tags, newTag]
      newTag = ''
    } catch (e) {
      error = e.message
    }
  }

  async function removeTag(tag) {
    await api.removeTag(entityId, tag)
    tags = tags.filter((t) => t !== tag)
  }
</script>

{#if hasAny}
  <div class="state-editor">
    <h3>Your tracking</h3>

    {#if stateConfig.status.length > 0}
      <div class="row">
        <label for="st-status">status</label>
        <select id="st-status" bind:value={status}>
          <option value="">(none)</option>
          {#each stateConfig.status as value (value)}
            <option {value}>{value}</option>
          {/each}
        </select>
      </div>
    {/if}

    {#if stateConfig.rating}
      <div class="row">
        <label for="st-rating">rating</label>
        <input
          id="st-rating"
          type="number"
          min={stateConfig.rating[0]}
          max={stateConfig.rating[1]}
          bind:value={rating}
        />
        <span class="muted">{stateConfig.rating[0]}..{stateConfig.rating[1]}</span>
      </div>
    {/if}

    {#if stateConfig.progress}
      <div class="row">
        <label for="st-progress">progress</label>
        <input id="st-progress" placeholder={'{"season": 1, "episode": 1}'} bind:value={progress} />
      </div>
    {/if}

    {#if stateConfig.notes}
      <div class="row">
        <label for="st-notes">notes</label>
        <textarea id="st-notes" rows="2" bind:value={notes}></textarea>
      </div>
    {/if}

    {#each stateConfig.custom as field (field.id)}
      <div class="row">
        <label for={`st-${field.id}`}>{field.id}</label>
        {#if field.type === 'enum'}
          <select id={`st-${field.id}`} bind:value={custom[field.id]}>
            <option value={undefined}>(none)</option>
            {#each field.values as value (value)}
              <option {value}>{value}</option>
            {/each}
          </select>
        {:else if field.type === 'bool'}
          <input id={`st-${field.id}`} type="checkbox" bind:checked={custom[field.id]} />
        {:else if field.type === 'number'}
          <input
            id={`st-${field.id}`}
            type="number"
            value={custom[field.id] ?? ''}
            oninput={(e) => (custom[field.id] = e.target.value === '' ? undefined : Number(e.target.value))}
          />
        {:else if field.type === 'date'}
          <input id={`st-${field.id}`} type="date" bind:value={custom[field.id]} />
        {:else}
          <input id={`st-${field.id}`} bind:value={custom[field.id]} />
        {/if}
      </div>
    {/each}

    {#if stateConfig.tags}
      <div class="row">
        <label for="st-tag">tags</label>
        <span class="tags">
          {#each tags as tag (tag)}
            <span class="tag">{tag}<button onclick={() => removeTag(tag)}>×</button></span>
          {/each}
          <input
            id="st-tag"
            placeholder="add tag"
            bind:value={newTag}
            onkeydown={(e) => e.key === 'Enter' && addTag()}
          />
        </span>
      </div>
    {/if}

    <div class="row">
      <button class="primary" onclick={save}>Save</button>
      {#if saved}<span class="muted">saved</span>{/if}
      {#if error}<span class="error">{error}</span>{/if}
    </div>
  </div>
{/if}
