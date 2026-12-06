# Continuous integration

MalwareGuard checks dependency advisories, static analysis, secret exposure,
builds and tests on pushes and pull requests to main. Each job must pass before
the change is ready to merge.

In GitHub, open Settings > Branches > Branch protection rules for main. Require
all five MalwareGuard job checks and enable "Require branches to be up to date
before merging". A failing required job then blocks merging until it is fixed.
