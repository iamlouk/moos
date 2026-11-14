-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowAllEscapesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{""\\"\\u0024\\\\\\b\\f\\n\\r\\tツa\\u0007b\\u0010c""}}
