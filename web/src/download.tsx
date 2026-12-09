import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './site/site.css'
import { Download } from './site/Download'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Download />
  </StrictMode>,
)
