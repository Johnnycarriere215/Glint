import "@fontsource-variable/inter";
import "./styles/app.css";
import { mount } from "svelte";
import LayoutEditor from "./layout/LayoutEditor.svelte";

document.addEventListener("contextmenu", (e) => e.preventDefault());
mount(LayoutEditor, { target: document.getElementById("layout")! });
