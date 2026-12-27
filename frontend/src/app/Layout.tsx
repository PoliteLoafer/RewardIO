import { Link, Outlet } from 'react-router'
import { useAuth } from '../features/auth/context.ts'
import { SignOutButton } from '../features/auth/SignOutButton.tsx'

/** The frame around every page. */
export function Layout() {
  const { session } = useAuth()

  return (
    <>
      <header className="site-header">
        <Link to="/" className="brand">
          RewardIO
        </Link>
        {session.status === 'user' && (
          <nav>
            <Link to="/account">{session.user.name}</Link>
            <SignOutButton />
          </nav>
        )}
      </header>
      <main>
        <Outlet />
      </main>
    </>
  )
}
