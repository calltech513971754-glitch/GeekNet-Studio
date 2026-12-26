//! The pages, inside the program, so that there is one file to install and nothing to lose.

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

pub static PAGES: &[(&str, &str, &[u8])] = &[
    ("/", "text/html; charset=utf-8", include_bytes!("../web/index.html")),
    ("/theme.js", JS, include_bytes!("../web/theme.js")),
    ("/words.js", JS, include_bytes!("../web/words.js")),
    ("/icons.js", JS, include_bytes!("../web/icons.js")),
    ("/qr.js", JS, include_bytes!("../web/qr.js")),
    ("/app.js", JS, include_bytes!("../web/app.js")),
    ("/timeline.js", JS, include_bytes!("../web/timeline.js")),
    ("/keys.js", JS, include_bytes!("../web/keys.js")),
    ("/plugs.js", JS, include_bytes!("../web/plugs.js")),
    ("/tune.js", JS, include_bytes!("../web/tune.js")),
    ("/copies.js", JS, include_bytes!("../web/copies.js")),
    ("/library.js", JS, include_bytes!("../web/library.js")),
    ("/sample.js", JS, include_bytes!("../web/sample.js")),
    ("/score.js", JS, include_bytes!("../web/score.js")),
    ("/instruments.js", JS, include_bytes!("../web/instruments.js")),
    ("/korg.js", JS, include_bytes!("../web/korg.js")),
    ("/style.css", CSS, include_bytes!("../web/style.css")),
    ("/licenses.txt", "text/plain; charset=utf-8", include_bytes!("../web/licenses.txt")),
    ("/logo.png", "image/png", include_bytes!("../web/logo.png")),
    ("/logo-light.png", "image/png", include_bytes!("../web/logo-light.png")),
    ("/icon.png", "image/png", include_bytes!("../web/icon.png")),
    ("/heebo-hebrew.woff2", "font/woff2", include_bytes!("../web/heebo-hebrew.woff2")),
    ("/heebo-latin.woff2", "font/woff2", include_bytes!("../web/heebo-latin.woff2")),
];
