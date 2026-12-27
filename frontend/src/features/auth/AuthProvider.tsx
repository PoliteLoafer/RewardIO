import { type ReactNode, useCallback, useEffect, useMemo, useState } from 'react'
import { ApiError, handleSignedOut } from '../../shared/api.ts'
import { authApi } from './api.ts'
import { type Auth, AuthContext, type Session } from './context.ts'

const GUEST: Session = { status: 'guest' }

/**
 * Knows who is signed in. The session itself is a cookie that scripts cannot read, so the provider
 * asks the server once at the start, and from then on follows what the API answers: a 401 from any
 * call means that the session has ended.
 */
export function AuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<Session>({ status: 'loading' })

  const refresh = useCallback(async () => {
    try {
      setSession({ status: 'user', user: await authApi.me() })
    } catch (error) {
      if (!(error instanceof ApiError)) throw error
      // A 401 has been handled below.
      if (error.status !== 401) setSession({ status: 'unknown', message: error.message })
    }
  }, [])

  useEffect(() => {
    const undo = handleSignedOut(() => setSession(GUEST))
    void refresh()
    return undo
  }, [refresh])

  const auth = useMemo<Auth>(
    () => ({
      session,
      refresh,
      signIn: async (login, password) => {
        setSession({ status: 'user', user: await authApi.signIn(login, password) })
      },
      signOut: async () => {
        await authApi.signOut()
        setSession(GUEST)
      },
      signOutEverywhere: async () => {
        await authApi.signOutEverywhere()
        setSession(GUEST)
      },
    }),
    [session, refresh],
  )

  return <AuthContext value={auth}>{children}</AuthContext>
}
