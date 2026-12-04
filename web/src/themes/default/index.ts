import './style.css'
import { defineTheme } from '../../theme-sdk'
import Home from './HomePage.vue'
import Header from './PublicHeader.vue'
import Footer from './Footer.vue'
import DetailExtra from './DetailExtra.vue'
import NodeCard from './NodeCard.vue'
import Overview from './Overview.vue'

export default defineTheme({
  slots: {
    Home,
    Header,
    Footer,
    NodeCard,
    Overview,
    DetailExtra,
  },
})
