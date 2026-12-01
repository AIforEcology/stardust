Stargrain is the AIforE Subscriber Plugin. Stargrain is a member of the Omnigauge Suite of open-source metering, delivering transparent data on AI (and cloud) usage and ecological impacts. Wherever a token is generated or a query runs, it records what was used, what it cost, and what it cost the planet (electricity, CO₂e, water). It shows the result as a compact code such as B2-M, and it will soon be able to route residual emissions to vetted carbon-removal providers.

**About the names:** Project Stardust is AIforE's internal code name for this work, which is why this repository is called `stardust`. Our open-source products are the Omnigauge Suite, which includes the Stargrain AI app extensions.

**New in 0.1.6:** a fix for the first event after a Stargrain Core reset, which could be refused and lost. Events sent with a key now leave the user to Core, which takes it from the key. Registration also runs one at a time, so the popup and the background can no longer register twice and file usage under a user the popup doesn't show. Nothing else changes for users.

**Install:** the zip below (`stargrain-extension-<version>.zip`; `stargrain-extension.zip` is the same file) is the store package for the Chrome Web Store and Microsoft Edge Add-ons. To try it now, unzip it and load the folder at `chrome://extensions` with Developer mode on. Default Core: https://core.aifore.org.
