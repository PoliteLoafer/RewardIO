import { useState } from 'react'
import { Link } from 'react-router'
import { Card, Field, Form, Notice } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { authApi } from '../api.ts'

export function ForgotPasswordPage() {
  const [email, setEmail] = useState('')
  const [sent, setSent] = useState(false)
  const state = useSubmit(async () => {
    await authApi.forgotPassword(email)
    setSent(true)
  })

  return (
    <Card title="Forgot your password?">
      {sent ? (
        // The same for every address: the server does not say whether an account has it.
        <Notice kind="success">
          If an account uses {email}, we have sent it a link to set a new password. The link works
          for an hour.
        </Notice>
      ) : (
        <Form button="Send the link" state={state}>
          <Field
            label="Email of your account"
            type="email"
            autoComplete="email"
            value={email}
            onChange={setEmail}
          />
        </Form>
      )}
      <p>
        <Link to="/sign-in">Back to sign in</Link>
      </p>
    </Card>
  )
}
