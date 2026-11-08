-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowAllEscapesA.dhall | FileCheck %s

-- CHECK: {{""\\"\\u0024\\\\\\b\\f\\n\\r\\tツa\\u0007b\\u0010c""}}
