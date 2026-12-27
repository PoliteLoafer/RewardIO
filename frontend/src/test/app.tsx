import { render } from '@testing-library/react'
import { StrictMode } from 'react'
import { BrowserRouter } from 'react-router'
import { vi } from 'vitest'
import { App } from '../app/App.tsx'
import type { User } from '../features/auth/api.ts'
import { AuthProvider } from '../features/auth/AuthProvider.tsx'

export const ALICE: User = {
  login: 'alice',
  name: 'Alice Smith',
  email: 'alice@example.com',
  email_verified: false,
  role: 'User',
}

type Answer = [status: number, body?: unknown, headers?: Record<string, string>]

/**
 * The backend, as far as a test needs it. `answers` maps `POST /signin` to what it answers from now
 * on, and may be changed during the test.
 */
export function fakeBackend(answers: Record<string, Answer>) {
  const calls: { route: string; body: unknown; address: string }[] = []

  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const route = `${init.method} ${url.replace(/^\/api/, '')}`
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined
    calls.push({ route, body, address: window.location.href })
    const answer = answers[route]
    if (answer === undefined) throw new Error(`the test has no answer for ${route}`)
    const [status, responseBody, headers] = answer
    return new Response(responseBody === undefined ? null : JSON.stringify(responseBody), {
      status,
      headers,
    })
  })

  return { answers, calls, sent: (route: string) => calls.filter((call) => call.route === route) }
}

export const SIGNED_OUT: Answer = [401, { error: 'Unauthorized' }]

/** Opens the site at `path`, as `main.tsx` does. */
export function openSite(path: string) {
  window.history.replaceState(null, '', path)
  return render(
    <StrictMode>
      <BrowserRouter>
        <AuthProvider>
          <App />
        </AuthProvider>
      </BrowserRouter>
    </StrictMode>,
  )
}
