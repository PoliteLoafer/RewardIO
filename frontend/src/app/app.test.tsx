import { screen } from '@testing-library/react'
import { expect, test } from 'vitest'
import { fakeBackend, openSite, SIGNED_OUT } from '../test/app.tsx'

test('an unknown address says so and leads to the start page', async () => {
  fakeBackend({ 'GET /me': SIGNED_OUT })
  openSite('/nowhere')

  await screen.findByRole('heading', { name: 'Page not found' })
  expect(screen.getByRole('link', { name: 'Go to the start page' }).getAttribute('href')).toBe('/')
})
