-- RUN: %dhall --parse %lang/tests/parser/success/unit/ToMapAnnotA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{toMap x : T}}
