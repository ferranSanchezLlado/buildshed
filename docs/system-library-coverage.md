# System and scripting libraries

First ten results in the linked source order on 2026-12-01. NuGet covers .NET rather than exclusively C#; Gallery and CRAN count downloads, not users. The Go and shell lists use stars within a self-tagged topic, not a census of all libraries. R counts are for the RStudio CRAN mirror for 2026-10-31 through 2026-11-29.

| Rank | [NuGet: total downloads](https://www.nuget.org/packages?sortby=totalDownloads-desc) | [Go: library topic, stars](https://api.github.com/search/repositories?q=language%3AGo%20topic%3Alibrary%20fork%3Afalse%20archived%3Afalse&sort=stars&order=desc&per_page=10) | [R: monthly downloads](https://cranlogs.r-pkg.org/top/last-month/10) | [Shell: bash-library topic, stars](https://github.com/topics/bash-library?o=desc&s=stars) | [PowerShell Gallery: downloads](https://www.powershellgallery.com/packages?SortBy=Downloads&SortOrder=Desc) |
|---:|---|---|---|---|---|
| 1 | Newtonsoft.Json | dgraph-io/badger | rlang (2,255,765) | pirate/bash-utils | PSWindowsUpdate |
| 2 | Microsoft.Extensions.DependencyInjection | patrickmn/go-cache | ggplot2 (2,078,701) | hassio-addons/bashio | Az.Accounts |
| 3 | Microsoft.Extensions.Logging | dgraph-io/ristretto | cli (1,946,848) | gavinlyonsrepo/bashmultitool | DellBIOSProvider |
| 4 | System.Text.Json | grpc-ecosystem/go-grpc-middleware | lifecycle (1,811,490) | mjsarfatti/beddu | PackageManagement |
| 5 | Microsoft.Bcl.AsyncInterfaces | MontFerret/ferret | Rcpp (1,779,620) | asumbek/wshocket | SpeculationControl |
| 6 | Azure.Core | pterm/pterm | vctrs (1,778,206) | attogram/ollama-bash-lib | Az.Storage |
| 7 | Serilog | duke-git/lancet | glue (1,673,583) | iusmac/boxlib | PowerShellGet |
| 8 | Microsoft.IdentityModel.Abstractions | alecthomas/chroma | dplyr (1,653,844) | evanthegrayt/grayt-bash-library | AWS.Tools.Common |
| 9 | Microsoft.Identity.Client | vugu/vugu | withr (1,637,618) | ColasNahaboo/colas-bash-lib | Az.Resources |
| 10 | System.Diagnostics.EventLog | schollz/progressbar | fs (1,619,775) | uhop/options.bash | Az.Compute |

| Ecosystem | What the cleaner does with these libraries' artifacts |
|---|---|
| .NET | Shared build signature: `obj/project.assets.json` beside a project file. A sibling `obj` does not identify what is in `bin`. `.trx` and `.binlog` are review-only beside project files or directly in `TestResults`. Logs, credentials and application JSON are not caches. |
| Go | Shared dependency signature: `vendor/modules.txt` beside `go.mod`, subject to normal Git and tree checks. No global module-store rule. Badger databases, cache snapshots and serialized values may be the only persisted copy. |
| R | A package check directory with `00check.log` beside `DESCRIPTION` is recognized. Installed package libraries, plots, `.RData` and data frames are not inferred disposable. |
| Shell | Sourced scripts are project code. No library-name cleanup. The Autoconf rule requires `autom4te.cache/requests` and configure input; shell history, generated configure scripts and Makefiles are not selected by name. |
| PowerShell | No rule for installed modules, machine configuration, authentication state or cloud resources. A Pester suite enables review of its sibling `TestResults.xml`. |
