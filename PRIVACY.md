# Privacy policy

Hatoba is an open-source SSH client, made by ScarletKc. It has no ads. It sends its developer [usage statistics](#usage-statistics), which don't identify you and which you can turn off.

This policy covers the Hatoba apps and the website at [hatoba.fog.moe](https://hatoba.fog.moe).

## On your device

Your data, such as hosts, keys, and passwords, is kept in an encrypted vault on your device. Some credentials are kept in the system's credential store. Hatoba also writes local logs for troubleshooting, which stay on your device unless you share them.

## What leaves your device

- **Connections you make.** Hatoba connects to the servers you choose.
- **Sync, if you turn it on.** Your data is encrypted on your device before it is uploaded to storage in your own account or on your own server. The storage provider can see the encrypted data and its metadata, such as the number and size of items, times, and IP addresses, but not its contents.
- **The AI assistant, if you set it up.** Hatoba sends the AI providers you set up what the assistant needs to work, such as your messages and attachments, terminal output, host names, and the results of the tools it runs. Other services you set up for it, such as web search or MCP servers, receive what they need to do their part. Anything that appears in a terminal, a tool result, or text you write can reach these services.
- **Updates and public data.** Hatoba checks for new versions, downloads updates, and fetches public data such as model information. These requests carry nothing that identifies you.
- **Usage statistics, unless you turn them off.** Hatoba tells its developer which features are used and on which systems, as described [below](#usage-statistics).
- **Links you open.** Links that Hatoba opens in your browser can include basic details, such as the app version and your operating system.

Each of these services sees your IP address and handles what it receives under its own privacy policy.

## Usage statistics

The usage statistics help decide which systems and features to work on first, and are used for nothing else. Hatoba tells you about them before it keeps or sends any: until you close that notice or use the switch in Settings, there are none.

While you use Hatoba, it sends a report at most once a day, with:

- Hatoba's version and how it was installed, such as by the installer or a package manager
- the operating system and its version, such as Windows 11, macOS 26, or Ubuntu 24.04, and the processor type; a Linux distribution that isn't a common one is only called "other"
- the language Hatoba is shown in, and the system's language without its region
- roughly how long Hatoba has been in use on this computer: under a week, under a month, under six months, or longer
- whether this is the first report of the week or the month from this computer
- for the last day you used Hatoba before that: which features you used, such as SFTP or port forwarding; the AI providers you used, by name only if Hatoba has a template for them; and the names of the operating systems of the servers you connected to over SSH, such as Ubuntu, without their versions or how many there were

A report never contains the addresses, names, or number of your hosts, user names, commands, file names, terminal output, conversations with the AI assistant, or the models you use. It has no ID, neither of you nor of your computer, so two reports from the same computer can't be linked.

The reports go to a service that the developer runs on Cloudflare. It adds each report to that day's totals and keeps only the totals. It uses your IP address to limit how many reports one address can send, and doesn't store it. Because nothing in the totals can be traced to you, a report can't be looked up or deleted after it is sent.

To turn the statistics off, choose **Turn Off** in the notice, or turn off **Send usage statistics** in **Settings → General**, where you can also see what the next report contains. Hatoba then sends no more reports, and deletes what it had kept for the next one. The choice applies to that computer.

## The website

hatoba.fog.moe is a static site. It sets no cookies and has no analytics or tracking. Your browser remembers the language you pick, and nothing is sent anywhere for it. The site's hosting providers see the requests your browser makes, as for any website.

## Changes

This policy changes with Hatoba. Every change is in [the history of this file](https://github.com/scarletkc/Hatoba/commits/main/PRIVACY.md).

## Contact

Ask a question about this policy in [an issue](https://github.com/scarletkc/Hatoba/issues). For a security vulnerability, follow the [security policy](SECURITY.md).
