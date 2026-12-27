import { act, fireEvent, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, test, vi } from 'vitest'
import { ALICE, fakeBackend, openSite, SIGNED_OUT } from '../../test/app.tsx'

const PASSWORD = 'correct horse battery staple'

async function fillIn(fields: Record<string, string>) {
  for (const [label, value] of Object.entries(fields)) {
    const field = await screen.findByLabelText(label)
    await userEvent.clear(field)
    await userEvent.type(field, value)
  }
}

const click = async (name: string) => userEvent.click(await screen.findByRole('button', { name }))

describe('signing in', () => {
  test('a guest signs in and gets to the page they wanted', async () => {
    const backend = fakeBackend({ 'GET /me': SIGNED_OUT, 'POST /signin': [200, ALICE] })
    openSite('/account')

    await fillIn({ Login: 'alice', Password: PASSWORD })
    await click('Sign in')

    await screen.findByRole('heading', { name: 'Your account' })
    expect(window.location.pathname).toBe('/account')
    expect(backend.sent('POST /signin')[0].body).toEqual({ login: 'alice', password: PASSWORD })
  })

  test('a wrong password shows the message and keeps the form', async () => {
    fakeBackend({
      'GET /me': SIGNED_OUT,
      'POST /signin': [401, { error: 'Invalid login or password' }],
    })
    openSite('/sign-in')

    await fillIn({ Login: 'alice', Password: 'guess' })
    await click('Sign in')

    expect((await screen.findByRole('alert')).textContent).toBe('Invalid login or password')
    expect(screen.getByLabelText<HTMLInputElement>('Login').value).toBe('alice')
  })

  test('a locked login counts down and can be tried again after', async () => {
    fakeBackend({
      'GET /me': SIGNED_OUT,
      'POST /signin': [429, { error: 'Too many attempts, try again later' }, { 'Retry-After': '2' }],
    })
    openSite('/sign-in')
    fireEvent.change(await screen.findByLabelText('Login'), { target: { value: 'alice' } })
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'guess' } })
    const button = screen.getByRole<HTMLButtonElement>('button', { name: 'Sign in' })

    vi.useFakeTimers()
    fireEvent.click(button)
    await act(() => vi.advanceTimersByTimeAsync(0))
    expect(screen.getByRole('alert').textContent).toContain('(in 2 seconds)')
    expect(button.disabled).toBe(true)

    await act(() => vi.advanceTimersByTimeAsync(2000))
    expect(button.disabled).toBe(false)
  })

  test('signing up signs in too', async () => {
    const backend = fakeBackend({
      'GET /me': SIGNED_OUT,
      'POST /signup': [201, ALICE],
      'POST /signin': [200, ALICE],
    })
    openSite('/sign-up')

    await fillIn({
      Name: 'Alice Smith',
      Login: 'alice',
      Email: 'alice@example.com',
      Password: PASSWORD,
    })
    await click('Sign up')

    await screen.findByRole('heading', { name: 'Hello, Alice Smith!' })
    expect(backend.sent('POST /signup')[0].body).toEqual({
      name: 'Alice Smith',
      login: 'alice',
      email: 'alice@example.com',
      password: PASSWORD,
    })
  })
})

describe('the session', () => {
  test('a 401 from any call leads back to the sign-in form', async () => {
    const backend = fakeBackend({
      'GET /me': [200, ALICE],
      'POST /me/verification-email': SIGNED_OUT,
    })
    openSite('/account')

    backend.answers['GET /me'] = SIGNED_OUT
    await click('Send the link again')

    await screen.findByRole('heading', { name: 'Sign in' })
  })

  test('a server that fails is not taken for being signed out', async () => {
    const backend = fakeBackend({ 'GET /me': [500, { error: 'Internal server error' }] })
    openSite('/')

    expect((await screen.findByRole('alert')).textContent).toBe('Internal server error')
    backend.answers['GET /me'] = [200, ALICE]
    await click('Try again')

    await screen.findByRole('heading', { name: 'Hello, Alice Smith!' })
  })

  test('a failed sign-out says so and keeps the user', async () => {
    const backend = fakeBackend({
      'GET /me': [200, ALICE],
      'POST /logout': [500, { error: 'Internal server error' }],
    })
    openSite('/')

    await click('Sign out')
    expect((await screen.findByRole('alert')).textContent).toContain('Could not sign out')

    backend.answers['POST /logout'] = [204]
    await click('Sign out')
    await screen.findByRole('heading', { name: 'Sign in' })
  })
})

describe('emailed links', () => {
  test('the verification page uses the link once and hides the token', async () => {
    const backend = fakeBackend({ 'GET /me': SIGNED_OUT, 'POST /email/verify': [204] })
    openSite('/verify-email#token=secret-token')

    expect((await screen.findByRole('status')).textContent).toBe('Your email is confirmed.')
    const calls = backend.sent('POST /email/verify')
    expect(calls).toHaveLength(1)
    expect(calls[0].body).toEqual({ token: 'secret-token' })
    // Gone from the address bar.
    expect(window.location.href).toBe('http://localhost:5173/verify-email')
  })

  test('a used link is fine if the email is verified', async () => {
    fakeBackend({
      'GET /me': [200, { ...ALICE, email_verified: true }],
      'POST /email/verify': [400, { error: 'Link is invalid or has expired' }],
    })
    openSite('/verify-email#token=used-token')

    expect((await screen.findByRole('status')).textContent).toBe('Your email is confirmed.')
  })

  test('an expired link says what to do', async () => {
    fakeBackend({
      'GET /me': SIGNED_OUT,
      'POST /email/verify': [400, { error: 'Link is invalid or has expired' }],
    })
    openSite('/verify-email#token=old-token')

    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('This link has expired or was already used.')
    expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull()
  })

  test('a verification that could not be done is tried again with the same link', async () => {
    const backend = fakeBackend({
      'GET /me': SIGNED_OUT,
      'POST /email/verify': [500, { error: 'Internal server error' }],
    })
    openSite('/verify-email#token=secret-token')
    expect((await screen.findByRole('alert')).textContent).toBe('Internal server error')

    backend.answers['POST /email/verify'] = [204]
    await click('Try again')

    await screen.findByText('Your email is confirmed.')
    expect(backend.sent('POST /email/verify')[1].body).toEqual({ token: 'secret-token' })
  })

  test('the reset page sends nothing until the user submits', async () => {
    const backend = fakeBackend({ 'GET /me': SIGNED_OUT, 'POST /password/reset': [204] })
    openSite('/reset-password#token=secret-token')

    await screen.findByLabelText('New password')
    await waitFor(() => expect(window.location.hash).toBe(''))
    expect(backend.sent('POST /password/reset')).toHaveLength(0)

    await fillIn({ 'New password': PASSWORD })
    await click('Set the password')

    await screen.findByText('Sign in with the new password')
    const [call, ...others] = backend.sent('POST /password/reset')
    expect(others).toHaveLength(0)
    expect(call.body).toEqual({ token: 'secret-token', new_password: PASSWORD })
    expect(call.address).toBe('http://localhost:5173/reset-password')
  })

  test('a refused new password can be corrected', async () => {
    const error = 'password must be 15 to 128 characters long'
    const backend = fakeBackend({ 'GET /me': SIGNED_OUT, 'POST /password/reset': [400, { error }] })
    openSite('/reset-password#token=secret-token')

    await fillIn({ 'New password': 'short' })
    await click('Set the password')
    expect((await screen.findByRole('alert')).textContent).toBe(error)

    backend.answers['POST /password/reset'] = [204]
    await fillIn({ 'New password': PASSWORD })
    await click('Set the password')
    await screen.findByText('Sign in with the new password')
  })

  test('a link without a token asks for a new one', async () => {
    fakeBackend({ 'GET /me': SIGNED_OUT })
    openSite('/reset-password')

    expect((await screen.findByRole('alert')).textContent).toContain('not complete')
    expect(screen.queryByLabelText('New password')).toBeNull()
  })
})

test('asking for a reset says the same whoever has the address', async () => {
  const backend = fakeBackend({ 'GET /me': SIGNED_OUT, 'POST /password/forgot': [202] })
  openSite('/forgot-password')

  await fillIn({ 'Email of your account': 'alice@example.com' })
  await click('Send the link')

  expect((await screen.findByRole('status')).textContent).toContain('If an account uses')
  expect(backend.sent('POST /password/forgot')[0].body).toEqual({ email: 'alice@example.com' })
})

test('changing the password keeps the user signed in', async () => {
  const backend = fakeBackend({ 'GET /me': [200, ALICE], 'PUT /me/password': [204] })
  openSite('/account')

  await fillIn({ 'Current password': PASSWORD, 'New password': 'a brand new long passphrase' })
  await click('Change password')

  expect((await screen.findByRole('status')).textContent).toContain('Your password is changed')
  expect(backend.sent('PUT /me/password')[0].body).toEqual({
    current_password: PASSWORD,
    new_password: 'a brand new long passphrase',
  })
})
