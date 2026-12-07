# Privacy Policy

TI-ReSpire is a local, offline-first open-source application licensed under the [MIT License](LICENSE).

## Data Collection

TI-ReSpire does **not** collect, store, or transmit:

- Telemetry, usage analytics, or crash reports
- Personal information, accounts, or device identifiers
- Your `.tns` documents, TI-Basic source code, or handheld files

All document editing, local calculator simulation, settings, drafts, and backups stay on your machine. USB communication happens directly between TI-ReSpire and your locally connected TI-Nspire CX II handheld. The optional MCP server (`ti-respire-cli mcp`) communicates locally over standard I/O only.

## Network Connections

The desktop application makes only one automatic outbound network request:

1. **Update check on startup**: Queries the GitHub Releases API (`https://api.github.com/repos/SkyExit/TI-ReSpire/releases?per_page=100`) using the HTTP header `User-Agent: TI-ReSpire/<version>` to check whether a newer release is available.
2. **User-initiated update download**: Only when you explicitly choose to download or install an update does TI-ReSpire download the matching installer package from `https://github.com/SkyExit/TI-ReSpire/releases/download/...` or open the GitHub Releases page in your web browser.

When these requests contact GitHub, standard network metadata (such as your IP address and the `User-Agent` header) is handled by GitHub in accordance with the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Contact

For privacy or security questions, please open an issue at [github.com/SkyExit/TI-ReSpire/issues](https://github.com/SkyExit/TI-ReSpire/issues).
