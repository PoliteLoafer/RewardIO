import { createContext, useContext } from 'react'
import type { User } from './api.ts'

/** Who uses the site in this browser, as far as is known. */
export type Session =
  | { status: 'loading' }
  | { status: 'guest' }
  | { status: 'user'; user: User }
  /** The server could not say. The user may well be signed in. */
  | { status: 'unknown'; message: string }

export interface Auth {
  session: Session
  /** Asks the server who is signed in. */
  refresh: () => Promise<void>
  signIn: (login: string, password: string) => Promise<void>
  signOut: () => Promise<void>
  signOutEverywhere: () => Promise<void>
}

export const AuthContext = createContext<Auth | null>(null)

export function useAuth(): Auth {
  const auth = useContext(AuthContext)
  if (auth === null) throw new Error('useAuth needs an AuthProvider above it')
  return auth
}

/** The signed-in user, for pages behind `SignedInOnly`. */
export function useUser(): User {
  const { session } = useAuth()
  if (session.status !== 'user') throw new Error('useUser is for pages behind SignedInOnly')
  return session.user
}
