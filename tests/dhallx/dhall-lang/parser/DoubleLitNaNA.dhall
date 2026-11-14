-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNaNA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{NaN}}
