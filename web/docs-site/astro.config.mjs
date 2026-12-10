import { defineConfig } from 'astro/config'
import starlight from '@astrojs/starlight'

export default defineConfig({
  base: '/aeris/docs/',
  integrations: [
    starlight({
      title: 'Aeris Docs',
      description: 'Build, run, test, and understand the independent Rust browser engine.',
      logo: { src: './public/img/aeris.svg', replacesTitle: false },
      favicon: '/img/aeris.svg',
      customCss: ['./src/styles/aeris-docs.css'],
      social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/RavaniRoshan/aeris' }],
      editLink: {
        baseUrl: 'https://github.com/RavaniRoshan/aeris/edit/main/web/docs-site/',
      },
      sidebar: [
        {
          label: 'Start here',
          items: [
            { label: 'Overview', slug: 'index' },
            { label: 'Install the preview', slug: 'install' },
            { label: 'Build from source', slug: 'build' },
            { label: 'Run local pages', slug: 'run' },
          ],
        },
        {
          label: 'Understand Aeris',
          items: [
            { label: 'Architecture', slug: 'architecture' },
            { label: 'Security model', slug: 'security' },
            { label: 'Memory and performance', slug: 'performance' },
            { label: 'Features and limits', slug: 'features' },
          ],
        },
        {
          label: 'Evidence and project',
          items: [
            { label: 'Conformance results', slug: 'conformance' },
            { label: 'Troubleshooting', slug: 'troubleshooting' },
            { label: 'Contributing', slug: 'contributing' },
          ],
        },
      ],
    }),
  ],
})
