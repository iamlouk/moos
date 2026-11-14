-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/WithPrecedence3.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
