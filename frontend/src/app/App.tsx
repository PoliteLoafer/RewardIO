import { Route, Routes } from 'react-router'
import { GuestOnly, SignedInOnly } from '../features/auth/guards.tsx'
import { AccountPage } from '../features/auth/pages/AccountPage.tsx'
import { ForgotPasswordPage } from '../features/auth/pages/ForgotPasswordPage.tsx'
import { ResetPasswordPage } from '../features/auth/pages/ResetPasswordPage.tsx'
import { SignInPage } from '../features/auth/pages/SignInPage.tsx'
import { SignUpPage } from '../features/auth/pages/SignUpPage.tsx'
import { VerifyEmailPage } from '../features/auth/pages/VerifyEmailPage.tsx'
import { HomePage } from '../features/home/HomePage.tsx'
import { Layout } from './Layout.tsx'
import { NotFoundPage } from './NotFoundPage.tsx'

/** Every page of the site. A new feature adds its routes here. */
export function App() {
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route element={<SignedInOnly />}>
          <Route index element={<HomePage />} />
          <Route path="account" element={<AccountPage />} />
        </Route>

        <Route element={<GuestOnly />}>
          <Route path="sign-in" element={<SignInPage />} />
          <Route path="sign-up" element={<SignUpPage />} />
        </Route>

        {/* Open to everyone: the links in emails may be opened on any device. The backend builds
            the addresses of the last two, so they change together with it. */}
        <Route path="forgot-password" element={<ForgotPasswordPage />} />
        <Route path="reset-password" element={<ResetPasswordPage />} />
        <Route path="verify-email" element={<VerifyEmailPage />} />

        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  )
}
