import { describe, expect, test, vi } from 'vitest'
import { ApiError, request } from './api.ts'
import { formatWait } from './formatWait.ts'

function answer(response: Response) {
  vi.stubGlobal('fetch', () => Promise.resolve(response))
}

describe('request', () => {
  test('returns the body, or nothing for an empty one', async () => {
    answer(new Response('{"login":"alice"}'))
    expect(await request('GET', '/me')).toEqual({ login: 'alice' })

    answer(new Response(null, { status: 204 }))
    expect(await request('POST', '/logout')).toBeUndefined()
  })

  test('throws the message and the waiting time of the API', async () => {
    const headers = { 'Retry-After': '30' }
    answer(new Response('{"error":"Too many attempts"}', { status: 429, headers }))

    await expect(request('POST', '/signin', {})).rejects.toEqual(
      new ApiError(429, 'Too many attempts', 30),
    )
  })

  test('copes with an answer that is not from the API, and with none', async () => {
    answer(new Response('<h1>502 Bad Gateway</h1>', { status: 502 }))
    await expect(request('GET', '/me')).rejects.toMatchObject({
      status: 502,
      message: 'Something went wrong. Try again later.',
      retryAfterSecs: undefined,
    })

    vi.stubGlobal('fetch', () => Promise.reject(new TypeError('Failed to fetch')))
    await expect(request('GET', '/me')).rejects.toMatchObject({ status: 0 })
  })
})

test('formatWait picks a readable unit and never rounds down', () => {
  expect([1, 45, 60, 61, 3600, 86_100].map(formatWait)).toEqual([
    '1 second',
    '45 seconds',
    '1 minute',
    '2 minutes',
    '1 hour',
    '24 hours',
  ])
})
