-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitPositiveA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1\.23}}
