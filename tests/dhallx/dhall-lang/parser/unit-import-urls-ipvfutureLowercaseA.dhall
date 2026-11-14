-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/ipvfutureLowercaseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://@\[vbc\.sdd---78\$::0!~0\]}}
