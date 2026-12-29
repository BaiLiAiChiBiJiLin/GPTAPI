import {defineConfig} from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  // jsdom on Windows cannot import root-relative public images as file URLs.
  plugins:[vue({template:{transformAssetUrls:process.env.VITEST ? false : undefined}})],
  server:{
    host:'127.0.0.1',
    proxy:{'/api':{target:'http://127.0.0.1:'+(process.env.BAILI_PORT || '9151'), changeOrigin:false}}
  }
})
