// Populate the sidebar
//
// This is a script, and not included directly in the page, to control the total size of the book.
// The TOC contains an entry for each page, so if each page includes a copy of the TOC,
// the total size of the page becomes O(n**2).
class MDBookSidebarScrollbox extends HTMLElement {
    constructor() {
        super();
    }
    connectedCallback() {
        this.innerHTML = '<ol class="chapter"><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="index.html">Introduction</a></span></li><li class="chapter-item expanded "><li class="part-title">Getting started</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="install.html"><strong aria-hidden="true">1.</strong> Installation</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="getting-started.html"><strong aria-hidden="true">2.</strong> First steps</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="updates.html"><strong aria-hidden="true">3.</strong> Updates</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="upgrading-to-3.html"><strong aria-hidden="true">4.</strong> Upgrading to 3.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="upgrading-to-3-1.html"><strong aria-hidden="true">5.</strong> Upgrading from 3.0 to 3.1</a></span></li><li class="chapter-item expanded "><li class="part-title">Panes, tabs and windows</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="panes-and-tabs.html"><strong aria-hidden="true">6.</strong> Panes and tabs</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="windows.html"><strong aria-hidden="true">7.</strong> Windows</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="layouts.html"><strong aria-hidden="true">8.</strong> Saved layouts</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="workspaces.html"><strong aria-hidden="true">9.</strong> Workspaces</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="session.html"><strong aria-hidden="true">10.</strong> Session</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="persistent-sessions.html"><strong aria-hidden="true">11.</strong> Persistent sessions</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="mouse.html"><strong aria-hidden="true">12.</strong> Mouse</a></span></li><li class="chapter-item expanded "><li class="part-title">SSH and hosts</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="hosts.html"><strong aria-hidden="true">13.</strong> Hosts</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="host-cockpit.html"><strong aria-hidden="true">14.</strong> Host cockpit</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="host-info.html"><strong aria-hidden="true">15.</strong> Host info</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="user-host.html"><strong aria-hidden="true">16.</strong> user@host in the prompt</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="live-hosts.html"><strong aria-hidden="true">17.</strong> Live hosts</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tunnels.html"><strong aria-hidden="true">18.</strong> SSH tunnels</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="vpn.html"><strong aria-hidden="true">19.</strong> VPN for a pane</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="remote-devices.html"><strong aria-hidden="true">20.</strong> Remote access: pairing and devices</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="remote-paths.html"><strong aria-hidden="true">21.</strong> Remote access: relays and the direct path</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="sharing.html"><strong aria-hidden="true">22.</strong> Live sharing, security status, emergency stop</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="relay.html"><strong aria-hidden="true">23.</strong> Relay (patina-relay)</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="relay-management.html"><strong aria-hidden="true">24.</strong> Relay management</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="relay-sharing.html"><strong aria-hidden="true">25.</strong> Sharing over a relay</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="ssh-sharing.html"><strong aria-hidden="true">26.</strong> Shared ssh connections</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="connection-checks.html"><strong aria-hidden="true">27.</strong> Connection checks</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="check-profiles.html"><strong aria-hidden="true">28.</strong> Check profiles</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="password-filler.html"><strong aria-hidden="true">29.</strong> Password filler</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="secrets.html"><strong aria-hidden="true">30.</strong> Secrets</a></span><ol class="section"><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="secrets-locking.html"><strong aria-hidden="true">30.1.</strong> Locking the vault</a></span></li></ol><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="tmux.html"><strong aria-hidden="true">31.</strong> tmux</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="connection-types.html"><strong aria-hidden="true">32.</strong> Connection types: mosh, telnet</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="serial-console.html"><strong aria-hidden="true">33.</strong> Serial consoles</a></span></li><li class="chapter-item expanded "><li class="part-title">Broadcast</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="broadcast.html"><strong aria-hidden="true">34.</strong> Groups and broadcast</a></span></li><li class="chapter-item expanded "><li class="part-title">Commands and the shell</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="command-blocks.html"><strong aria-hidden="true">35.</strong> Command blocks</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="table-view.html"><strong aria-hidden="true">36.</strong> Table view</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="watch-mode.html"><strong aria-hidden="true">37.</strong> Watch mode</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="git-info.html"><strong aria-hidden="true">38.</strong> Git info</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="input-editor.html"><strong aria-hidden="true">39.</strong> Input editor</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="notifications.html"><strong aria-hidden="true">40.</strong> Notifications</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="job-overview.html"><strong aria-hidden="true">41.</strong> Job overview</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="coding-agents.html"><strong aria-hidden="true">42.</strong> Coding agents</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="rules.html"><strong aria-hidden="true">43.</strong> Rules</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="command-palette.html"><strong aria-hidden="true">44.</strong> Command palette</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="commands.html"><strong aria-hidden="true">45.</strong> Commands</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="snippets.html"><strong aria-hidden="true">46.</strong> Snippets</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="runbooks.html"><strong aria-hidden="true">47.</strong> Runbooks</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="team-library.html"><strong aria-hidden="true">48.</strong> Team library</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="file-browser.html"><strong aria-hidden="true">49.</strong> File browser</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="file-preview.html"><strong aria-hidden="true">50.</strong> File preview</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="ai-assistant.html"><strong aria-hidden="true">51.</strong> AI assistant</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="ai-docs.html"><strong aria-hidden="true">52.</strong> Documentation from command blocks</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="ai-agent.html"><strong aria-hidden="true">53.</strong> AI agent</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="semantic-search.html"><strong aria-hidden="true">54.</strong> Semantic search</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="drag-and-drop.html"><strong aria-hidden="true">55.</strong> Drag and drop</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="profiles.html"><strong aria-hidden="true">56.</strong> Profiles</a></span></li><li class="chapter-item expanded "><li class="part-title">Logs</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="evidence-log.html"><strong aria-hidden="true">57.</strong> Evidence log</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="case-file.html"><strong aria-hidden="true">58.</strong> Case files</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="soc-tools.html"><strong aria-hidden="true">59.</strong> SOC tools</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="soc-timeline-triage.html"><strong aria-hidden="true">60.</strong> Timeline and triage sets</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="recording.html"><strong aria-hidden="true">61.</strong> Bookmarks and the scrollback</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="log-highlighting.html"><strong aria-hidden="true">62.</strong> Log highlighting</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="time-zones.html"><strong aria-hidden="true">63.</strong> Time zones</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="presentation-mode.html"><strong aria-hidden="true">64.</strong> Presentation mode</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="clipboard-history.html"><strong aria-hidden="true">65.</strong> Clipboard history</a></span></li><li class="chapter-item expanded "><li class="part-title">Look and feel</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="colour-schemes.html"><strong aria-hidden="true">66.</strong> Colour schemes</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="fonts.html"><strong aria-hidden="true">67.</strong> Font</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="images.html"><strong aria-hidden="true">68.</strong> Images</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="performance-meter.html"><strong aria-hidden="true">69.</strong> Performance meter</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="extras.html"><strong aria-hidden="true">70.</strong> Extras</a></span></li><li class="chapter-item expanded "><li class="part-title">Plugins</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="plugins.html"><strong aria-hidden="true">71.</strong> Plugins</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="plugin-sidebars.html"><strong aria-hidden="true">72.</strong> Plugin sidebars</a></span></li><li class="chapter-item expanded "><li class="part-title">For administrators</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="policy.html"><strong aria-hidden="true">73.</strong> System policy</a></span></li><li class="chapter-item expanded "><li class="part-title">Settings and files</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="settings.html"><strong aria-hidden="true">74.</strong> Settings</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="configuration.html"><strong aria-hidden="true">75.</strong> Configuration file</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="formats.html"><strong aria-hidden="true">76.</strong> Files and formats</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="vault-format.html"><strong aria-hidden="true">77.</strong> The vault format 2</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="export-import.html"><strong aria-hidden="true">78.</strong> Export and import</a></span></li><li class="chapter-item expanded "><li class="part-title">Reference</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="shortcuts.html"><strong aria-hidden="true">79.</strong> Keyboard shortcuts</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="keyboard-operation.html"><strong aria-hidden="true">80.</strong> Keyboard operation</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="accessibility.html"><strong aria-hidden="true">81.</strong> Accessibility</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="compatibility.html"><strong aria-hidden="true">82.</strong> Compatibility</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="security.html"><strong aria-hidden="true">83.</strong> Security</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="protocol.html"><strong aria-hidden="true">84.</strong> Protocol of remote access</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="hybrid-crypto.html"><strong aria-hidden="true">85.</strong> Hybrid cryptography</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="building.html"><strong aria-hidden="true">86.</strong> Building from source</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="architecture-3.html"><strong aria-hidden="true">87.</strong> Architecture of 3.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="ui-foundation.html"><strong aria-hidden="true">88.</strong> UI foundation</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="settings-pages.html"><strong aria-hidden="true">89.</strong> Settings pages: the save rules</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="modules.html"><strong aria-hidden="true">90.</strong> Modules and dock points</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="customize.html"><strong aria-hidden="true">91.</strong> Customise the window</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="rights.html"><strong aria-hidden="true">92.</strong> Rights of 3.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="security-review-3.html"><strong aria-hidden="true">93.</strong> Security review of 3.0</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="security-review-3.1.html"><strong aria-hidden="true">94.</strong> Security review of 3.1</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="security-review-3.2.html"><strong aria-hidden="true">95.</strong> Security review of 3.2</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="security-review-3.3.html"><strong aria-hidden="true">96.</strong> Security review of 3.3</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="layout-tree.html"><strong aria-hidden="true">97.</strong> The layout tree</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="shell-widgets.html"><strong aria-hidden="true">98.</strong> The shell widgets</a></span></li><li class="chapter-item expanded "><li class="part-title">Help</li></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="faq.html"><strong aria-hidden="true">99.</strong> FAQ</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="troubleshooting.html"><strong aria-hidden="true">100.</strong> Troubleshooting</a></span></li><li class="chapter-item expanded "><span class="chapter-link-wrapper"><a href="known-limits.html"><strong aria-hidden="true">101.</strong> Known limits</a></span></li></ol>';
        // Set the current, active page, and reveal it if it's hidden
        let current_page = document.location.href.toString().split('#')[0].split('?')[0];
        if (current_page.endsWith('/')) {
            current_page += 'index.html';
        }
        const links = Array.prototype.slice.call(this.querySelectorAll('a'));
        const l = links.length;
        for (let i = 0; i < l; ++i) {
            const link = links[i];
            const href = link.getAttribute('href');
            if (href && !href.startsWith('#') && !/^(?:[a-z+]+:)?\/\//.test(href)) {
                link.href = path_to_root + href;
            }
            // The 'index' page is supposed to alias the first chapter in the book.
            // Check both with and without the '.html' suffix to be robust against pretty URLs
            if (link.href.replace(/\.html$/, '') === current_page.replace(/\.html$/, '')
                || i === 0
                && path_to_root === ''
                && current_page.endsWith('/index.html')) {
                link.classList.add('active');
                let parent = link.parentElement;
                while (parent) {
                    if (parent.tagName === 'LI' && parent.classList.contains('chapter-item')) {
                        parent.classList.add('expanded');
                    }
                    parent = parent.parentElement;
                }
            }
        }
        // Track and set sidebar scroll position
        this.addEventListener('click', e => {
            if (e.target.tagName === 'A') {
                const clientRect = e.target.getBoundingClientRect();
                const sidebarRect = this.getBoundingClientRect();
                sessionStorage.setItem('sidebar-scroll-offset', clientRect.top - sidebarRect.top);
            }
        }, { passive: true });
        const sidebarScrollOffset = sessionStorage.getItem('sidebar-scroll-offset');
        sessionStorage.removeItem('sidebar-scroll-offset');
        if (sidebarScrollOffset !== null) {
            // preserve sidebar scroll position when navigating via links within sidebar
            const activeSection = this.querySelector('.active');
            if (activeSection) {
                const clientRect = activeSection.getBoundingClientRect();
                const sidebarRect = this.getBoundingClientRect();
                const currentOffset = clientRect.top - sidebarRect.top;
                this.scrollTop += currentOffset - parseFloat(sidebarScrollOffset);
            }
        } else {
            // scroll sidebar to current active section when navigating via
            // 'next/previous chapter' buttons
            const activeSection = document.querySelector('#mdbook-sidebar .active');
            if (activeSection) {
                activeSection.scrollIntoView({ block: 'center' });
            }
        }
        // Toggle buttons
        const sidebarAnchorToggles = document.querySelectorAll('.chapter-fold-toggle');
        function toggleSection(ev) {
            ev.currentTarget.parentElement.parentElement.classList.toggle('expanded');
        }
        Array.from(sidebarAnchorToggles).forEach(el => {
            el.addEventListener('click', toggleSection);
        });
    }
}
window.customElements.define('mdbook-sidebar-scrollbox', MDBookSidebarScrollbox);


// ---------------------------------------------------------------------------
// Support for dynamically adding headers to the sidebar.

(function() {
    // This is used to detect which direction the page has scrolled since the
    // last scroll event.
    let lastKnownScrollPosition = 0;
    // This is the threshold in px from the top of the screen where it will
    // consider a header the "current" header when scrolling down.
    const defaultDownThreshold = 150;
    // Same as defaultDownThreshold, except when scrolling up.
    const defaultUpThreshold = 300;
    // The threshold is a virtual horizontal line on the screen where it
    // considers the "current" header to be above the line. The threshold is
    // modified dynamically to handle headers that are near the bottom of the
    // screen, and to slightly offset the behavior when scrolling up vs down.
    let threshold = defaultDownThreshold;
    // This is used to disable updates while scrolling. This is needed when
    // clicking the header in the sidebar, which triggers a scroll event. It
    // is somewhat finicky to detect when the scroll has finished, so this
    // uses a relatively dumb system of disabling scroll updates for a short
    // time after the click.
    let disableScroll = false;
    // Array of header elements on the page.
    let headers;
    // Array of li elements that are initially collapsed headers in the sidebar.
    // I'm not sure why eslint seems to have a false positive here.
    // eslint-disable-next-line prefer-const
    let headerToggles = [];
    // This is a debugging tool for the threshold which you can enable in the console.
    let thresholdDebug = false;

    // Updates the threshold based on the scroll position.
    function updateThreshold() {
        const scrollTop = window.pageYOffset || document.documentElement.scrollTop;
        const windowHeight = window.innerHeight;
        const documentHeight = document.documentElement.scrollHeight;

        // The number of pixels below the viewport, at most documentHeight.
        // This is used to push the threshold down to the bottom of the page
        // as the user scrolls towards the bottom.
        const pixelsBelow = Math.max(0, documentHeight - (scrollTop + windowHeight));
        // The number of pixels above the viewport, at least defaultDownThreshold.
        // Similar to pixelsBelow, this is used to push the threshold back towards
        // the top when reaching the top of the page.
        const pixelsAbove = Math.max(0, defaultDownThreshold - scrollTop);
        // How much the threshold should be offset once it gets close to the
        // bottom of the page.
        const bottomAdd = Math.max(0, windowHeight - pixelsBelow - defaultDownThreshold);
        let adjustedBottomAdd = bottomAdd;

        // Adjusts bottomAdd for a small document. The calculation above
        // assumes the document is at least twice the windowheight in size. If
        // it is less than that, then bottomAdd needs to be shrunk
        // proportional to the difference in size.
        if (documentHeight < windowHeight * 2) {
            const maxPixelsBelow = documentHeight - windowHeight;
            const t = 1 - pixelsBelow / Math.max(1, maxPixelsBelow);
            const clamp = Math.max(0, Math.min(1, t));
            adjustedBottomAdd *= clamp;
        }

        let scrollingDown = true;
        if (scrollTop < lastKnownScrollPosition) {
            scrollingDown = false;
        }

        if (scrollingDown) {
            // When scrolling down, move the threshold up towards the default
            // downwards threshold position. If near the bottom of the page,
            // adjustedBottomAdd will offset the threshold towards the bottom
            // of the page.
            const amountScrolledDown = scrollTop - lastKnownScrollPosition;
            const adjustedDefault = defaultDownThreshold + adjustedBottomAdd;
            threshold = Math.max(adjustedDefault, threshold - amountScrolledDown);
        } else {
            // When scrolling up, move the threshold down towards the default
            // upwards threshold position. If near the bottom of the page,
            // quickly transition the threshold back up where it normally
            // belongs.
            const amountScrolledUp = lastKnownScrollPosition - scrollTop;
            const adjustedDefault = defaultUpThreshold - pixelsAbove
                + Math.max(0, adjustedBottomAdd - defaultDownThreshold);
            threshold = Math.min(adjustedDefault, threshold + amountScrolledUp);
        }

        if (documentHeight <= windowHeight) {
            threshold = 0;
        }

        if (thresholdDebug) {
            const id = 'mdbook-threshold-debug-data';
            let data = document.getElementById(id);
            if (data === null) {
                data = document.createElement('div');
                data.id = id;
                data.style.cssText = `
                    position: fixed;
                    top: 50px;
                    right: 10px;
                    background-color: 0xeeeeee;
                    z-index: 9999;
                    pointer-events: none;
                `;
                document.body.appendChild(data);
            }
            data.innerHTML = `
                <table>
                  <tr><td>documentHeight</td><td>${documentHeight.toFixed(1)}</td></tr>
                  <tr><td>windowHeight</td><td>${windowHeight.toFixed(1)}</td></tr>
                  <tr><td>scrollTop</td><td>${scrollTop.toFixed(1)}</td></tr>
                  <tr><td>pixelsAbove</td><td>${pixelsAbove.toFixed(1)}</td></tr>
                  <tr><td>pixelsBelow</td><td>${pixelsBelow.toFixed(1)}</td></tr>
                  <tr><td>bottomAdd</td><td>${bottomAdd.toFixed(1)}</td></tr>
                  <tr><td>adjustedBottomAdd</td><td>${adjustedBottomAdd.toFixed(1)}</td></tr>
                  <tr><td>scrollingDown</td><td>${scrollingDown}</td></tr>
                  <tr><td>threshold</td><td>${threshold.toFixed(1)}</td></tr>
                </table>
            `;
            drawDebugLine();
        }

        lastKnownScrollPosition = scrollTop;
    }

    function drawDebugLine() {
        if (!document.body) {
            return;
        }
        const id = 'mdbook-threshold-debug-line';
        const existingLine = document.getElementById(id);
        if (existingLine) {
            existingLine.remove();
        }
        const line = document.createElement('div');
        line.id = id;
        line.style.cssText = `
            position: fixed;
            top: ${threshold}px;
            left: 0;
            width: 100vw;
            height: 2px;
            background-color: red;
            z-index: 9999;
            pointer-events: none;
        `;
        document.body.appendChild(line);
    }

    function mdbookEnableThresholdDebug() {
        thresholdDebug = true;
        updateThreshold();
        drawDebugLine();
    }

    window.mdbookEnableThresholdDebug = mdbookEnableThresholdDebug;

    // Updates which headers in the sidebar should be expanded. If the current
    // header is inside a collapsed group, then it, and all its parents should
    // be expanded.
    function updateHeaderExpanded(currentA) {
        // Add expanded to all header-item li ancestors.
        let current = currentA.parentElement;
        while (current) {
            if (current.tagName === 'LI' && current.classList.contains('header-item')) {
                current.classList.add('expanded');
            }
            current = current.parentElement;
        }
    }

    // Updates which header is marked as the "current" header in the sidebar.
    // This is done with a virtual Y threshold, where headers at or below
    // that line will be considered the current one.
    function updateCurrentHeader() {
        if (!headers || !headers.length) {
            return;
        }

        // Reset the classes, which will be rebuilt below.
        const els = document.getElementsByClassName('current-header');
        for (const el of els) {
            el.classList.remove('current-header');
        }
        for (const toggle of headerToggles) {
            toggle.classList.remove('expanded');
        }

        // Find the last header that is above the threshold.
        let lastHeader = null;
        for (const header of headers) {
            const rect = header.getBoundingClientRect();
            if (rect.top <= threshold) {
                lastHeader = header;
            } else {
                break;
            }
        }
        if (lastHeader === null) {
            lastHeader = headers[0];
            const rect = lastHeader.getBoundingClientRect();
            const windowHeight = window.innerHeight;
            if (rect.top >= windowHeight) {
                return;
            }
        }

        // Get the anchor in the summary.
        const href = '#' + lastHeader.id;
        const a = [...document.querySelectorAll('.header-in-summary')]
            .find(element => element.getAttribute('href') === href);
        if (!a) {
            return;
        }

        a.classList.add('current-header');

        updateHeaderExpanded(a);
    }

    // Updates which header is "current" based on the threshold line.
    function reloadCurrentHeader() {
        if (disableScroll) {
            return;
        }
        updateThreshold();
        updateCurrentHeader();
    }


    // When clicking on a header in the sidebar, this adjusts the threshold so
    // that it is located next to the header. This is so that header becomes
    // "current".
    function headerThresholdClick(event) {
        // See disableScroll description why this is done.
        disableScroll = true;
        setTimeout(() => {
            disableScroll = false;
        }, 100);
        // requestAnimationFrame is used to delay the update of the "current"
        // header until after the scroll is done, and the header is in the new
        // position.
        requestAnimationFrame(() => {
            requestAnimationFrame(() => {
                // Closest is needed because if it has child elements like <code>.
                const a = event.target.closest('a');
                const href = a.getAttribute('href');
                const targetId = href.substring(1);
                const targetElement = document.getElementById(targetId);
                if (targetElement) {
                    threshold = targetElement.getBoundingClientRect().bottom;
                    updateCurrentHeader();
                }
            });
        });
    }

    // Takes the nodes from the given head and copies them over to the
    // destination, along with some filtering.
    function filterHeader(source, dest) {
        const clone = source.cloneNode(true);
        clone.querySelectorAll('mark').forEach(mark => {
            mark.replaceWith(...mark.childNodes);
        });
        dest.append(...clone.childNodes);
    }

    // Scans page for headers and adds them to the sidebar.
    document.addEventListener('DOMContentLoaded', function() {
        const activeSection = document.querySelector('#mdbook-sidebar .active');
        if (activeSection === null) {
            return;
        }

        const main = document.getElementsByTagName('main')[0];
        headers = Array.from(main.querySelectorAll('h2, h3, h4, h5, h6'))
            .filter(h => h.id !== '' && h.children.length && h.children[0].tagName === 'A');

        if (headers.length === 0) {
            return;
        }

        // Build a tree of headers in the sidebar.

        const stack = [];

        const firstLevel = parseInt(headers[0].tagName.charAt(1));
        for (let i = 1; i < firstLevel; i++) {
            const ol = document.createElement('ol');
            ol.classList.add('section');
            if (stack.length > 0) {
                stack[stack.length - 1].ol.appendChild(ol);
            }
            stack.push({level: i + 1, ol: ol});
        }

        // The level where it will start folding deeply nested headers.
        const foldLevel = 3;

        for (let i = 0; i < headers.length; i++) {
            const header = headers[i];
            const level = parseInt(header.tagName.charAt(1));

            const currentLevel = stack[stack.length - 1].level;
            if (level > currentLevel) {
                // Begin nesting to this level.
                for (let nextLevel = currentLevel + 1; nextLevel <= level; nextLevel++) {
                    const ol = document.createElement('ol');
                    ol.classList.add('section');
                    const last = stack[stack.length - 1];
                    const lastChild = last.ol.lastChild;
                    // Handle the case where jumping more than one nesting
                    // level, which doesn't have a list item to place this new
                    // list inside of.
                    if (lastChild) {
                        lastChild.appendChild(ol);
                    } else {
                        last.ol.appendChild(ol);
                    }
                    stack.push({level: nextLevel, ol: ol});
                }
            } else if (level < currentLevel) {
                while (stack.length > 1 && stack[stack.length - 1].level > level) {
                    stack.pop();
                }
            }

            const li = document.createElement('li');
            li.classList.add('header-item');
            li.classList.add('expanded');
            if (level < foldLevel) {
                li.classList.add('expanded');
            }
            const span = document.createElement('span');
            span.classList.add('chapter-link-wrapper');
            const a = document.createElement('a');
            span.appendChild(a);
            a.href = '#' + header.id;
            a.classList.add('header-in-summary');
            filterHeader(header.children[0], a);
            a.addEventListener('click', headerThresholdClick);
            const nextHeader = headers[i + 1];
            if (nextHeader !== undefined) {
                const nextLevel = parseInt(nextHeader.tagName.charAt(1));
                if (nextLevel > level && level >= foldLevel) {
                    const toggle = document.createElement('a');
                    toggle.classList.add('chapter-fold-toggle');
                    toggle.classList.add('header-toggle');
                    toggle.addEventListener('click', () => {
                        li.classList.toggle('expanded');
                    });
                    const toggleDiv = document.createElement('div');
                    toggleDiv.textContent = '❱';
                    toggle.appendChild(toggleDiv);
                    span.appendChild(toggle);
                    headerToggles.push(li);
                }
            }
            li.appendChild(span);

            const currentParent = stack[stack.length - 1];
            currentParent.ol.appendChild(li);
        }

        const onThisPage = document.createElement('div');
        onThisPage.classList.add('on-this-page');
        onThisPage.append(stack[0].ol);
        const activeItemSpan = activeSection.parentElement;
        activeItemSpan.after(onThisPage);
    });

    document.addEventListener('DOMContentLoaded', reloadCurrentHeader);
    document.addEventListener('scroll', reloadCurrentHeader, { passive: true });
})();

