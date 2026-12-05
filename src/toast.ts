import "@fontsource-variable/inter";
import "./styles/app.css";
import { mount } from "svelte";
import Toast from "./toast/Toast.svelte";

document.addEventListener("contextmenu", (e) => e.preventDefault());
mount(Toast, { target: document.getElementById("toast")! });
