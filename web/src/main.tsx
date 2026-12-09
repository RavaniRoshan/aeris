import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './site/site.css'
import { Landing } from './site/Landing'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Landing />
  </StrictMode>,
)
