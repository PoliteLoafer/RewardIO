import { type Location, Navigate, Outlet, useLocation } from 'react-router'
import { Button } from '../../shared/Button.tsx'
import { Card, Notice } from '../../shared/ui.tsx'
import { useAuth } from './context.ts'

/** Pages for signed-in users. A guest signs in first and then comes back to the page. */
export function SignedInOnly() {
  const { session } = useAuth()
  const location = useLocation()

  if (session.status === 'user') return <Outlet />
  if (session.status === 'guest') return <Navigate to="/sign-in" state={{ from: location }} replace />
  return <SessionPending />
}

/** Pages that make no sense for a signed-in user, such as the sign-in form. */
export function GuestOnly() {
  const { session } = useAuth()
  const { state } = useLocation() as Location<{ from?: Location } | null>

  if (session.status === 'guest') return <Outlet />
  if (session.status === 'user') return <Navigate to={state?.from ?? '/'} replace />
  return <SessionPending />
}

function SessionPending() {
  const { session, refresh } = useAuth()

  if (session.status !== 'unknown') return <p className="loading">Loading…</p>
  return (
    <Card title="Something went wrong">
      <Notice kind="error">{session.message}</Notice>
      <Button onClick={() => void refresh()}>
        Try again
      </Button>
    </Card>
  )
}
