<script>
  import { api } from './lib/api.js'
  import { toasts } from './lib/toast.svelte.js'
  import Home from './lib/Home.svelte'
  import TrackerView from './lib/TrackerView.svelte'
  import EntityDetail from './lib/EntityDetail.svelte'
  import Settings from './lib/Settings.svelte'

  let manifests = $state([])
  let instances = $state([])
  let route = $state(parseRoute())
  let loadError = $state('')

  function parseRoute() {
    const hash = window.location.hash.slice(1) || '/'
    if (hash === '/settings') return { page: 'settings' }
    const tracker = hash.match(/^\/t\/(.+)$/)
    if (tracker) return { page: 'tracker', id: tracker[1] }
    const entity = hash.match(/^\/e\/(.+)$/)
    if (entity) return { page: 'entity', id: entity[1] }
    return { page: 'home' }
  }

  window.addEventListener('hashchange', () => (route = parseRoute()))

  function reload() {
    Promise.all([api.manifests(), api.instances()])
      .then(([m, i]) => {
        manifests = m
        instances = i
      })
      .catch((e) => (loadError = e.message))
  }
  reload()

  const currentInstance = $derived(
    route.page === 'tracker' ? instances.find((i) => i.id === route.id) : null
  )
  const currentManifest = $derived(
    currentInstance ? manifests.find((m) => m.id === currentInstance.plugin_id) : null
  )
</script>

<div class="shell">
  <header class="top">
    <h1><a href="#/">Lapidary</a></h1>
    <nav>
      {#each instances as instance (instance.id)}
        <a
          href={`#/t/${instance.id}`}
          class:active={route.page === 'tracker' && route.id === instance.id}
        >
          {instance.name}
        </a>
      {/each}
      <a href="#/settings" class:active={route.page === 'settings'}>settings</a>
    </nav>
  </header>

  {#if loadError}
    <p class="error">Cannot reach the daemon: {loadError}</p>
  {:else if route.page === 'settings'}
    <Settings {manifests} {instances} onchange={reload} />
  {:else if route.page === 'home'}
    <Home {manifests} {instances} />
  {:else if route.page === 'tracker' && currentInstance && currentManifest}
    <TrackerView instance={currentInstance} manifest={currentManifest} {manifests} {instances} />
  {:else if route.page === 'entity'}
    <EntityDetail entityId={route.id} {manifests} {instances} />
  {/if}

  <div class="toasts">
    {#each toasts as entry (entry.id)}
      <div class="toast" class:error={entry.type === 'error'}>{entry.message}</div>
    {/each}
  </div>

  <footer class="attribution">
    {#each manifests.filter((m) => m.attribution) as manifest (manifest.id)}
      <p class="muted small">{manifest.attribution}</p>
    {/each}
  </footer>
</div>
