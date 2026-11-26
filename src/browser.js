function browserAction(args, origin) {
    const ok = text => ({ok: true, text});
    const fail = text => ({ok: false, text});
    if (location.origin !== origin) return fail("The shared site changed.");
    const visible = el => el.isConnected && el.getClientRects().length &&
        getComputedStyle(el).visibility === "visible";
    const secret = el => el.matches('input[type=password],input[type=file]') ||
        /password|one-time-code|cc-number|cc-csc/i.test(el.autocomplete || "");
    const value = String(args.value ?? "");
    switch (args.action) {
        case "inspect": {
            const elements = Array.from(document.querySelectorAll(
                'a[href],button,input,textarea,select,[role=button],[contenteditable=true]'
            )).filter(el => visible(el) && !secret(el)).slice(0, 160);
            const token = Array.from(crypto.getRandomValues(new Uint32Array(2))).join("-");
            const targets = new Map();
            const rows = elements.map((el, i) => {
                const id = token + "-" + i;
                targets.set(id, el);
                const label = el.getAttribute("aria-label") || el.labels?.[0]?.innerText ||
                    el.innerText || el.placeholder || el.title || el.name || "";
                return id + " " + el.tagName.toLowerCase() + " " + label.trim().slice(0, 100);
            });
            window.__codexLiteTargets = targets;
            return ok(JSON.stringify({title: document.title, url: location.href,
                text: (document.body?.innerText || "").slice(0, 16000), elements: rows}));
        }
        case "click":
        case "fill": {
            const el = window.__codexLiteTargets?.get(args.target);
            if (!el || !visible(el) || secret(el) || el.matches(":disabled"))
                return fail("Element unavailable. Inspect again.");
            if (args.action === "click") {
                el.scrollIntoView({block: "nearest"});
                el.click();
            } else {
                if (el.readOnly) return fail("Field is read-only.");
                if (el.matches('textarea,input[type=text],input:not([type]),input[type=search],input[type=email],input[type=url],input[type=tel]')) {
                    const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
                    Object.getOwnPropertyDescriptor(proto, "value").set.call(el, value);
                } else if (el.isContentEditable) {
                    el.textContent = value;
                } else {
                    return fail("Choose a text field.");
                }
                el.dispatchEvent(new Event("input", {bubbles: true}));
                el.dispatchEvent(new Event("change", {bubbles: true}));
            }
            return ok("Done. Inspect for the resulting page state.");
        }
        case "scroll":
            if (!["up", "down"].includes(value)) return fail("Specify up or down.");
            window.scrollBy(0, (value === "up" ? -1 : 1) * innerHeight * 0.8);
            return ok("Scrolled.");
        case "navigate": {
            let url;
            try { url = new URL(value, location.href); } catch { return fail("Invalid URL."); }
            if (!["http:", "https:"].includes(url.protocol) || url.origin !== origin || url.username || url.password)
                return fail("Choose and share the new site from the address bar.");
            location.assign(url.href);
            return ok("Navigation requested.");
        }
        default: return fail("Unknown browser action.");
    }
}
