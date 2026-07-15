<script>
  import { api } from './api.js'
  import { toast } from './toast.svelte.js'

  let { entityId, stateConfig, current, tags: initialTags, entityFields = {}, onchange } = $props()

  let status = $state(current?.status ?? '')
  let rating = $state(current?.rating ?? 0)
  let season = $state(current?.progress?.season ?? 1)
  let episode = $state(current?.progress?.episode ?? 0)
  let position = $state(typeof current?.progress === 'number' ? current.progress : '')
  let notes = $state(current?.notes ?? '')
  let custom = $state({ ...(current?.custom ?? {}) })
  let tags = $state([...(initialTags ?? [])])
  let newTag = $state('')
  let addingTag = $state(false)
  let hoverStar = $state(0)

  const hasAny = $derived(
    stateConfig.status.length > 0 || stateConfig.rating ||
    stateConfig.progress !== 'none' || stateConfig.notes || stateConfig.tags ||
    stateConfig.custom.length > 0
  )
  const starMax = $derived(stateConfig.rating ? stateConfig.rating[1] : 0)
  const starsUsable = $derived(starMax > 0 && starMax <= 10)
  const maxSeason = $derived(entityFields.seasons ?? null)

  async function save(patch, message = null) {
    try {
      await api.setState(entityId, patch)
      if (message) toast(message)
      onchange?.()
    } catch (e) {
      toast(e.message, 'error')
    }
  }

  function setStatus(value) {
    status = value
    save({ status: value }, value)
  }

  function setRating(value) {
    rating = value
    save({ rating: value }, `Rated ${value}/${starMax}`)
  }

  function bumpSeason(delta) {
    season = Math.max(1, Number(season) + delta)
    if (maxSeason) season = Math.min(season, maxSeason)
    saveProgress()
  }

  function bumpEpisode(delta) {
    episode = Math.max(0, Number(episode) + delta)
    const patch = { progress: { season: Number(season), episode: Number(episode) } }
    // First advance implies you are watching.
    if (delta > 0 && !status && stateConfig.status.includes('watching')) {
      status = 'watching'
      patch.status = 'watching'
    }
    save(patch)
  }

  function saveProgress() {
    if (stateConfig.progress === 'season_episode') {
      save({ progress: { season: Number(season), episode: Number(episode) } })
    } else if (position !== '') {
      save({ progress: Number(position) })
    }
  }

  function saveCustom(fieldId) {
    save({ custom: { [fieldId]: custom[fieldId] ?? null } })
  }

  async function addTag() {
    if (!newTag) {
      addingTag = false
      return
    }
    try {
      await api.addTag(entityId, newTag)
      tags = [...tags, newTag]
      newTag = ''
      addingTag = false
    } catch (e) {
      toast(e.message, 'error')
    }
  }

  async function removeTag(tag) {
    await api.removeTag(entityId, tag)
    tags = tags.filter((t) => t !== tag)
  }
</script>

{#if hasAny}
  <div class="tracking">
    {#if stateConfig.status.length > 0}
      <div class="pill-group" role="group" aria-label="status">
        {#each stateConfig.status as value (value)}
          <button
            class="pill"
            class:active={status === value}
            onclick={() => setStatus(value)}
          >
            {value.replaceAll('-', ' ')}
          </button>
        {/each}
      </div>
    {/if}

    <div class="tracking-line">
      {#if stateConfig.rating}
        {#if starsUsable}
          <span class="stars" role="group" aria-label="rating" onmouseleave={() => (hoverStar = 0)}>
            {#each Array.from({ length: starMax }, (_, i) => i + 1) as star (star)}
              <button
                class="star"
                class:lit={star <= (hoverStar || rating)}
                aria-label={`rate ${star}`}
                onmouseenter={() => (hoverStar = star)}
                onclick={() => setRating(star)}
              >
                ★
              </button>
            {/each}
            {#if rating}<span class="muted small">{rating}/{starMax}</span>{/if}
          </span>
        {:else}
          <label class="inline">
            ★
            <input
              type="number"
              aria-label="rating"
              min={stateConfig.rating[0]}
              max={starMax}
              bind:value={rating}
              onchange={() => setRating(Number(rating))}
            />
          </label>
        {/if}
      {/if}

      {#if stateConfig.progress === 'season_episode'}
        <span class="stepper" aria-label="progress">
          <button onclick={() => bumpSeason(-1)} aria-label="previous season">−</button>
          <span class="pos">S{season}</span>
          <button onclick={() => bumpSeason(1)} aria-label="next season">+</button>
          <button onclick={() => bumpEpisode(-1)} aria-label="previous episode">−</button>
          <span class="pos">E{episode}</span>
          <button class="advance" onclick={() => bumpEpisode(1)}>+1 ep</button>
          {#if maxSeason}
            <span class="muted small">/ {maxSeason} seasons</span>
          {/if}
        </span>
      {:else if stateConfig.progress === 'number'}
        <span class="stepper" aria-label="progress">
          <button onclick={() => { position = Math.max(0, Number(position || 0) - 1); saveProgress() }}>−</button>
          <span class="pos">at {position || 0}</span>
          <button class="advance" onclick={() => { position = Number(position || 0) + 1; saveProgress() }}>+1</button>
        </span>
      {/if}
    </div>

    {#each stateConfig.custom as field (field.id)}
      <div class="tracking-line">
        <label class="inline" for={`st-${field.id}`}>{field.id.replaceAll('_', ' ')}</label>
        {#if field.type === 'enum'}
          <select id={`st-${field.id}`} bind:value={custom[field.id]} onchange={() => saveCustom(field.id)}>
            <option value={undefined}>(none)</option>
            {#each field.values as value (value)}
              <option {value}>{value}</option>
            {/each}
          </select>
        {:else if field.type === 'bool'}
          <input
            id={`st-${field.id}`}
            type="checkbox"
            bind:checked={custom[field.id]}
            onchange={() => saveCustom(field.id)}
          />
        {:else if field.type === 'number'}
          <input
            id={`st-${field.id}`}
            type="number"
            value={custom[field.id] ?? ''}
            onchange={(e) => {
              custom[field.id] = e.target.value === '' ? null : Number(e.target.value)
              saveCustom(field.id)
            }}
          />
        {:else if field.type === 'date'}
          <input
            id={`st-${field.id}`}
            type="date"
            bind:value={custom[field.id]}
            onchange={() => saveCustom(field.id)}
          />
        {:else}
          <input
            id={`st-${field.id}`}
            bind:value={custom[field.id]}
            onchange={() => saveCustom(field.id)}
          />
        {/if}
      </div>
    {/each}

    {#if stateConfig.tags || stateConfig.notes}
      <div class="tracking-line">
        {#if stateConfig.tags}
          <span class="tags">
            {#each tags as tag (tag)}
              <span class="tag">{tag}<button onclick={() => removeTag(tag)}>×</button></span>
            {/each}
            {#if addingTag}
              <input
                class="tag-input"
                aria-label="add tag"
                bind:value={newTag}
                onkeydown={(e) => e.key === 'Enter' && addTag()}
                onblur={addTag}
              />
            {:else}
              <button class="ghost" onclick={() => (addingTag = true)}>+ tag</button>
            {/if}
          </span>
        {/if}

        {#if stateConfig.notes}
          <details class="notes">
            <summary>{notes ? 'Notes' : 'Add notes'}</summary>
            <textarea aria-label="notes" rows="3" bind:value={notes}></textarea>
            <button onclick={() => save({ notes }, 'Notes saved')}>Save</button>
          </details>
        {/if}
      </div>
    {/if}
  </div>
{/if}
