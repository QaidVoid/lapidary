// Thin client for the Lapidary HTTP API.

async function request(path, options = {}) {
  const response = await fetch(path, {
    headers: { 'content-type': 'application/json' },
    ...options,
  })
  if (!response.ok) {
    throw new Error(`${response.status}: ${await response.text()}`)
  }
  if (response.status === 204) return null
  return response.json()
}

export const api = {
  manifests: () => request('/api/manifests'),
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
}

/// Best-effort display title for an entity, from common field names.
export function titleOf(fields) {
  return fields.title ?? fields.name ?? fields.id ?? '(untitled)'
}
