// Tiny toast store: push messages, they expire on their own.

export const toasts = $state([])

let nextId = 0

export function toast(message, type = 'info') {
  const entry = { id: ++nextId, message, type }
  toasts.push(entry)
  setTimeout(() => {
    const index = toasts.indexOf(entry)
    if (index >= 0) toasts.splice(index, 1)
  }, type === 'error' ? 6000 : 2500)
}
