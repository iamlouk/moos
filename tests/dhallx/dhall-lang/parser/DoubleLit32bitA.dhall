-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLit32bitA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{5555\.5}}
