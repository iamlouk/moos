-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationMissingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{missing as Location}}
