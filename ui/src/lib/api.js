// Thin client for the Lapidary HTTP API.

async function request(path, options = {}) {
  const response = await fetch(path, {
    headers: { 'content-type': 'application/json' },
    ...options,
  })
  if (!response.ok) {
    throw new Error(`${response.status}: ${await response.text()}`)
  }
  const text = await response.text()
  return text ? JSON.parse(text) : null
}

export const api = {
  manifests: () => request('/api/manifests'),
  stats: () => request('/api/stats'),
  deleteEntity: (id) => request(`/api/entities/${id}`, { method: 'DELETE' }),
  instances: () => request('/api/instances'),
  search: (body) => request('/api/search', { method: 'POST', body: JSON.stringify(body) }),
  entity: (id) => request(`/api/entities/${id}`),
  setState: (id, body) =>
    request(`/api/entities/${id}/state`, { method: 'PUT', body: JSON.stringify(body) }),
  addTag: (id, tag) =>
    request(`/api/entities/${id}/tags/${encodeURIComponent(tag)}`, { method: 'PUT' }),
  removeTag: (id, tag) =>
    request(`/api/entities/${id}/tags/${encodeURIComponent(tag)}`, { method: 'DELETE' }),
  triggerSync: (id) => request(`/api/instances/${id}/sync`, { method: 'POST' }),
  runs: (id) => request(`/api/instances/${id}/runs`),
  createInstance: (body) =>
    request('/api/instances', { method: 'POST', body: JSON.stringify(body) }),
  lookup: (id, q) => request(`/api/instances/${id}/lookup?q=${encodeURIComponent(q)}`),
  importOne: (id, reference) =>
    request(`/api/instances/${id}/import`, {
      method: 'POST',
      body: JSON.stringify({ reference }),
    }),
}

/// Resolves the manifest-declared image field value for an entity, if any.
export function imageOf(hit, manifests, instances) {
  const instance = instances.find((i) => i.id === hit.instance_id)
  const manifest = manifests.find((m) => m.id === instance?.plugin_id)
  const kind = manifest?.kinds.find((k) => k.id === hit.kind)
  const field = kind?.fields.find((f) => f.type === 'image')
  const value = field ? hit.fields[field.id] : null
  return value || null
}

/// Best-effort display title for an entity, from common field names.
export function titleOf(fields) {
  return fields.title ?? fields.name ?? fields.id ?? '(untitled)'
}
