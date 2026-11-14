-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationLocalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./local/import as Location}}
