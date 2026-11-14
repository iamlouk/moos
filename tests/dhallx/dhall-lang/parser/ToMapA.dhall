-- RUN: %dhall --parse %lang/tests/parser/success/unit/ToMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{toMap x}}
