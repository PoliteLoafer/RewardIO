import { Button } from '../../shared/Button.tsx'
import { useSubmit } from '../../shared/useSubmit.ts'
import { useAuth } from './context.ts'

export function SignOutButton() {
  const { signOut } = useAuth()
  const state = useSubmit(signOut)

  return (
    <>
      <Button variant="outline" size="small" onClick={state.submit} disabled={state.disabled}>
        Sign out
      </Button>
      {/* The session may still be live, so the user has to know. */}
      {state.error !== undefined && <span role="alert">Could not sign out: {state.error}</span>}
    </>
  )
}
