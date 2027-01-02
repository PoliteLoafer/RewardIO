import { useState } from 'react'
import { Button } from '../../../shared/Button.tsx'
import { Card, Field, Form, Notice } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { ApiError } from '../../../shared/api.ts'
import { authApi } from '../api.ts'
import { useAuth, useUser } from '../context.ts'
import { NewPasswordField } from '../PasswordField.tsx'

export function AccountPage() {
  const user = useUser()

  return (
    <>
      <Card title="Your account">
        <dl>
          <dt>Name</dt>
          <dd>{user.name}</dd>
          <dt>Login</dt>
          <dd>{user.login}</dd>
          <dt>Email</dt>
          <dd>
            {user.email} ({user.email_verified ? 'confirmed' : 'not confirmed'})
          </dd>
        </dl>
        {!user.email_verified && <EmailReminder />}
      </Card>
      <ChangePassword />
      <SignOutEverywhere />
    </>
  )
}

function EmailReminder() {
  const { refresh } = useAuth()
  const [sent, setSent] = useState(false)
  const state = useSubmit(async () => {
    try {
      await authApi.sendVerificationEmail()
      setSent(true)
    } catch (error) {
      // Confirmed in the meantime, for example on a phone: show that instead of an error.
      if (!(error instanceof ApiError && error.status === 409)) throw error
      await refresh()
    }
  })

  return (
    <>
      <p>We have sent you a link to confirm your email. Check your inbox, and the spam folder.</p>
      {sent && <Notice kind="success">A new link is on its way.</Notice>}
      {state.error !== undefined && <Notice kind="error">{state.error}</Notice>}
      <Button onClick={state.submit} disabled={state.disabled}>
        Send the link again
      </Button>
    </>
  )
}

function ChangePassword() {
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [done, setDone] = useState(false)
  const state = useSubmit(async () => {
    setDone(false)
    await authApi.changePassword(current, next)
    setCurrent('')
    setNext('')
    setDone(true)
  })

  return (
    <Card title="Change password">
      <Form button="Change password" state={state}>
        <Field
          label="Current password"
          type="password"
          autoComplete="current-password"
          value={current}
          onChange={setCurrent}
        />
        <NewPasswordField value={next} onChange={setNext} />
      </Form>
      {done && (
        <Notice kind="success">
          Your password is changed. Your other devices have been signed out.
        </Notice>
      )}
    </Card>
  )
}

function SignOutEverywhere() {
  const { signOutEverywhere } = useAuth()
  const state = useSubmit(signOutEverywhere)

  return (
    <Card title="Devices">
      <p>Lost a device, or signed in on someone else's? This signs you out on all of them.</p>
      {state.error !== undefined && <Notice kind="error">{state.error}</Notice>}
      <Button onClick={state.submit} disabled={state.disabled}>
        Sign out everywhere
      </Button>
    </Card>
  )
}
