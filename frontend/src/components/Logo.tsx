// The Loop Rodeo wordmark, cropped to the artwork. Colour comes from the
// `.logo` rule (fill) and the stroke class on the "OO" path, which is a
// stroked line rather than a filled shape.
export function Logo() {
  return (
    <svg
      viewBox="96 120 1408 160"
      xmlns="http://www.w3.org/2000/svg"
      className="logo w-[150px]"
      role="img"
      aria-label="Loop Rodeo"
    >
      <path d="M 96 120 H 160 V 146 H 146 V 250 H 190 V 228 H 220 V 280 H 96 V 254 H 110 V 146 H 96 Z" />
      <path
        d="M 378 176 L 338 136 H 294 L 262 168 V 232 L 294 264 H 338 L 466 136 H 510 L 542 168 V 232 L 510 264 H 466 L 426 224"
        fill="none"
        className="stroke-foreground"
        strokeWidth="32"
        strokeLinejoin="miter"
        strokeMiterlimit="4"
        strokeLinecap="butt"
      />
      <path
        fillRule="evenodd"
        d="M 582 120 H 682 L 706 144 V 200 L 682 224 H 632 V 254 H 646 V 280 H 582 V 254 H 596 V 146 H 582 Z M 632 150 H 660 L 670 160 V 184 L 660 194 H 632 Z"
      />
      <path
        fillRule="evenodd"
        d="M 784 120 H 886 L 910 144 V 196 L 886 220 L 908 254 H 916 V 280 H 874 L 846 222 H 834 V 254 H 848 V 280 H 784 V 254 H 798 V 146 H 784 Z M 834 150 H 864 L 874 160 V 182 L 864 192 H 834 Z"
      />
      <path
        fillRule="evenodd"
        d="M 966 120 H 1036 L 1064 148 V 252 L 1036 280 H 966 L 938 252 V 148 Z M 986 150 H 1016 L 1028 162 V 238 L 1016 250 H 986 L 974 238 V 162 Z"
      />
      <path
        fillRule="evenodd"
        d="M 1086 120 H 1186 L 1214 148 V 252 L 1186 280 H 1086 V 254 H 1100 V 146 H 1086 Z M 1136 150 H 1166 L 1178 162 V 238 L 1166 250 H 1136 Z"
      />
      <path d="M 1236 120 H 1356 V 168 H 1328 V 150 H 1286 V 185 H 1332 V 215 H 1286 V 250 H 1328 V 232 H 1356 V 280 H 1236 V 254 H 1250 V 146 H 1236 Z" />
      <path
        fillRule="evenodd"
        d="M 1406 120 H 1476 L 1504 148 V 252 L 1476 280 H 1406 L 1378 252 V 148 Z M 1426 150 H 1456 L 1468 162 V 238 L 1456 250 H 1426 L 1414 238 V 162 Z"
      />
    </svg>
  );
}
