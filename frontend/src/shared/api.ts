/** An answer of the API other than 2xx, or no answer at all (`status` 0). */
export class ApiError extends Error {
  readonly status: number
  /** How long to wait before trying again, when the server says so. */
  readonly retryAfterSecs: number | undefined

  constructor(status: number, message: string, retryAfterSecs?: number) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.retryAfterSecs = retryAfterSecs
  }
}

let onSignedOut: () => void = () => {}

/**
 * Sets what happens when the API answers 401, which means that nobody is signed in: the session
 * ended, or was never there. Returns a function that undoes it.
 */
export function handleSignedOut(handler: () => void): () => void {
  onSignedOut = handler
  return () => {
    onSignedOut = () => {}
  }
}

/**
 * Calls the API on the page's own origin, which is what makes the browser send the session cookie.
 * `path` is relative to `/api`.
 */
export async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  let response: Response
  try {
    response = await fetch(`/api${path}`, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    })
  } catch {
    throw new ApiError(0, 'Could not reach the server. Check your connection and try again.')
  }

  if (response.ok) {
    // 202 and 204 come without a body.
    const text = await response.text()
    return (text === '' ? undefined : JSON.parse(text)) as T
  }

  if (response.status === 401) {
    onSignedOut()
  }
  const retryAfter = Number(response.headers.get('Retry-After') ?? Number.NaN)
  throw new ApiError(
    response.status,
    await errorMessage(response),
    Number.isFinite(retryAfter) ? retryAfter : undefined,
  )
}

/** The API's errors are `{ "error": "<message>" }`. A proxy in front of it may answer otherwise. */
async function errorMessage(response: Response): Promise<string> {
  try {
    const body: unknown = await response.json()
    if (typeof body === 'object' && body !== null && 'error' in body) {
      return String(body.error)
    }
  } catch {
    // Not JSON.
  }
  return 'Something went wrong. Try again later.'
}
