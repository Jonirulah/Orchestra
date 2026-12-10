import { mount } from 'svelte';
import './fonts.css'; // bundled terminal fonts (lib/fontlist.ts BUNDLED_FONTS)
import './app.css';
import App from './App.svelte';

mount(App, { target: document.getElementById('app')! });
