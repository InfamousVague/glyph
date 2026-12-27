(ref) => { const el = U.get(ref); if (!el) return null;
        el.scrollIntoView({block: "center", inline: "center", behavior: "instant"});
        const rs = Array.from(el.getClientRects()).filter(r => r.width > 0 && r.height > 0); const r = rs[0] || el.getBoundingClientRect();
        const x = r.left + r.width / 2, y = r.top + r.height / 2, hit = document.elementFromPoint(x, y);
        let over = null;
        if (hit && hit !== el && !el.contains(hit) && !hit.contains(el) && hit.control !== el) {
          const t = String(hit.getAttribute('aria-label') || hit.innerText || hit.value || '').replace(/\s+/g, ' ').trim().slice(0, 60);
          over = hit.tagName.toLowerCase() + (t ? ' "' + t + '"' : '');
        }
        return {x, y, w: r.width, h: r.height, over}; }
