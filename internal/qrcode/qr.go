package qrcode

import (
	"errors"
	"fmt"
	"strings"
)

// Pure-Go ISO/IEC 18004 QR Code encoder (Byte mode, Error Correction Level L,
// Versions 1 through 10 — up to 271 bytes) with zero external dependencies.

type versionSpec struct {
	version    int
	dataBytes  int
	ecPerBlock int
	g1Blocks   int
	g1Data     int
	g2Blocks   int
	g2Data     int
	maxPayload int
	align      []int
}

var specs = []versionSpec{
	{1, 19, 7, 1, 19, 0, 0, 17, nil},
	{2, 34, 10, 1, 34, 0, 0, 32, []int{6, 18}},
	{3, 55, 15, 1, 55, 0, 0, 53, []int{6, 22}},
	{4, 80, 20, 1, 80, 0, 0, 78, []int{6, 26}},
	{5, 108, 26, 1, 108, 0, 0, 106, []int{6, 30}},
	{6, 136, 18, 2, 68, 0, 0, 134, []int{6, 34}},
	{7, 156, 20, 2, 78, 0, 0, 154, []int{6, 22, 38}},
	{8, 194, 24, 2, 97, 0, 0, 192, []int{6, 24, 42}},
	{9, 232, 30, 2, 116, 0, 0, 230, []int{6, 26, 46}},
	{10, 274, 18, 2, 68, 2, 69, 271, []int{6, 28, 50}},
}

// Matrix holds the rendered QR symbol modules (true = dark).
type Matrix struct {
	Version int
	Size    int
	Modules [][]bool
}

// Encode builds an ISO/IEC 18004 QR matrix (EC Level L, Byte mode).
func Encode(text string) (*Matrix, error) {
	raw := []byte(text)
	if len(raw) == 0 {
		return nil, errors.New("qr payload is empty")
	}
	var spec *versionSpec
	for i := range specs {
		if len(raw) <= specs[i].maxPayload {
			spec = &specs[i]
			break
		}
	}
	if spec == nil {
		return nil, fmt.Errorf("qr payload too long (%d bytes, max 271)", len(raw))
	}

	codewords := buildCodewords(raw, *spec)
	size := 17 + 4*spec.version

	base := makeGrid(size)
	fnMask := makeGrid(size)

	placeFinders(base, fnMask, size)
	placeTiming(base, fnMask, size)
	placeAlignments(base, fnMask, spec.align)
	reserveFormatAndVersion(base, fnMask, size, spec.version)
	placeDataBits(base, fnMask, size, codewords)

	bestMask := 0
	bestPenalty := 1 << 30
	var bestGrid [][]bool
	for mask := 0; mask < 8; mask++ {
		cand := cloneGrid(base)
		applyMask(cand, fnMask, size, mask)
		writeFormatBits(cand, size, mask)
		if spec.version >= 7 {
			writeVersionBits(cand, size, spec.version)
		}
		p := evaluatePenalty(cand, size)
		if p < bestPenalty {
			bestPenalty = p
			bestMask = mask
			bestGrid = cand
		}
	}
	_ = bestMask
	return &Matrix{Version: spec.version, Size: size, Modules: bestGrid}, nil
}

// RenderSVG produces a crisp, self-contained SVG QR code suitable for phone cameras.
func RenderSVG(text string, quietZone int) (string, error) {
	if quietZone < 2 {
		quietZone = 4
	}
	m, err := Encode(text)
	if err != nil {
		return "", err
	}
	dim := m.Size + quietZone*2
	var path strings.Builder
	path.Grow(m.Size * m.Size * 4)
	for r := 0; r < m.Size; r++ {
		c := 0
		for c < m.Size {
			if !m.Modules[r][c] {
				c++
				continue
			}
			runStart := c
			for c < m.Size && m.Modules[r][c] {
				c++
			}
			runLen := c - runStart
			fmt.Fprintf(&path, "M%d,%dh%dv1h-%dz", runStart+quietZone, r+quietZone, runLen, runLen)
		}
	}
	return fmt.Sprintf(
		`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" shape-rendering="crispEdges"><rect width="%d" height="%d" fill="#ffffff" rx="2"/><path d="%s" fill="#090c14"/></svg>`,
		dim, dim, dim, dim, path.String(),
	), nil
}

func buildCodewords(raw []byte, spec versionSpec) []byte {
	var bits []byte
	pushBits := func(val, width int) {
		for i := width - 1; i >= 0; i-- {
			bits = append(bits, byte((val>>i)&1))
		}
	}

	// Byte mode indicator (0100)
	pushBits(0x4, 4)
	if spec.version <= 9 {
		pushBits(len(raw), 8)
	} else {
		pushBits(len(raw), 16)
	}
	for _, b := range raw {
		pushBits(int(b), 8)
	}

	targetBits := spec.dataBytes * 8
	term := targetBits - len(bits)
	if term > 4 {
		term = 4
	}
	for i := 0; i < term; i++ {
		bits = append(bits, 0)
	}
	for len(bits)%8 != 0 {
		bits = append(bits, 0)
	}

	data := make([]byte, 0, spec.dataBytes)
	for i := 0; i < len(bits); i += 8 {
		var v byte
		for j := 0; j < 8; j++ {
			v = (v << 1) | bits[i+j]
		}
		data = append(data, v)
	}
	padBytes := []byte{0xEC, 0x11}
	for i := 0; len(data) < spec.dataBytes; i++ {
		data = append(data, padBytes[i&1])
	}

	// Split into RS blocks and compute EC codewords
	var dataBlocks [][]byte
	var ecBlocks [][]byte
	gen := rsGenerator(spec.ecPerBlock)
	offset := 0
	for i := 0; i < spec.g1Blocks; i++ {
		blk := data[offset : offset+spec.g1Data]
		offset += spec.g1Data
		dataBlocks = append(dataBlocks, blk)
		ecBlocks = append(ecBlocks, rsRemainder(blk, gen))
	}
	for i := 0; i < spec.g2Blocks; i++ {
		blk := data[offset : offset+spec.g2Data]
		offset += spec.g2Data
		dataBlocks = append(dataBlocks, blk)
		ecBlocks = append(ecBlocks, rsRemainder(blk, gen))
	}

	// Interleave data codewords, then EC codewords
	maxDataLen := spec.g1Data
	if spec.g2Data > maxDataLen {
		maxDataLen = spec.g2Data
	}
	out := make([]byte, 0, spec.dataBytes+(spec.g1Blocks+spec.g2Blocks)*spec.ecPerBlock)
	for i := 0; i < maxDataLen; i++ {
		for _, blk := range dataBlocks {
			if i < len(blk) {
				out = append(out, blk[i])
			}
		}
	}
	for i := 0; i < spec.ecPerBlock; i++ {
		for _, blk := range ecBlocks {
			out = append(out, blk[i])
		}
	}
	return out
}

func gfMul(x, y byte) byte {
	var z byte
	for i := 7; i >= 0; i-- {
		msb := (z & 0x80) != 0
		z <<= 1
		if msb {
			z ^= 0x1D
		}
		if (y>>uint(i))&1 != 0 {
			z ^= x
		}
	}
	return z
}

func rsGenerator(degree int) []byte {
	res := make([]byte, degree)
	res[degree-1] = 1
	var root byte = 1
	for i := 0; i < degree; i++ {
		for j := 0; j < degree; j++ {
			res[j] = gfMul(res[j], root)
			if j+1 < degree {
				res[j] ^= res[j+1]
			}
		}
		root = gfMul(root, 0x02)
	}
	return res
}

func rsRemainder(data, gen []byte) []byte {
	rem := make([]byte, len(gen))
	for _, b := range data {
		factor := b ^ rem[0]
		copy(rem, rem[1:])
		rem[len(rem)-1] = 0
		for i, g := range gen {
			rem[i] ^= gfMul(g, factor)
		}
	}
	return rem
}

func makeGrid(n int) [][]bool {
	g := make([][]bool, n)
	for i := range g {
		g[i] = make([]bool, n)
	}
	return g
}

func cloneGrid(src [][]bool) [][]bool {
	out := make([][]bool, len(src))
	for i := range src {
		out[i] = make([]bool, len(src[i]))
		copy(out[i], src[i])
	}
	return out
}

func setFn(grid, fnMask [][]bool, r, c int, dark bool) {
	if r < 0 || c < 0 || r >= len(grid) || c >= len(grid) {
		return
	}
	grid[r][c] = dark
	fnMask[r][c] = true
}

func placeFinders(grid, fnMask [][]bool, size int) {
	drawFinder := func(top, left int) {
		for dr := -1; dr <= 7; dr++ {
			for dc := -1; dc <= 7; dc++ {
				r, c := top+dr, left+dc
				if r < 0 || c < 0 || r >= size || c >= size {
					continue
				}
				dist := dr
				if dist < 0 {
					dist = -dist
				}
				// Use distance from center (3,3)
				ar := dr - 3
				if ar < 0 {
					ar = -ar
				}
				ac := dc - 3
				if ac < 0 {
					ac = -ac
				}
				m := ar
				if ac > m {
					m = ac
				}
				dark := m != 2 && m != 4
				setFn(grid, fnMask, r, c, dark)
			}
		}
	}
	drawFinder(0, 0)
	drawFinder(0, size-7)
	drawFinder(size-7, 0)
}

func placeTiming(grid, fnMask [][]bool, size int) {
	for i := 8; i < size-8; i++ {
		dark := i%2 == 0
		setFn(grid, fnMask, 6, i, dark)
		setFn(grid, fnMask, i, 6, dark)
	}
}

func placeAlignments(grid, fnMask [][]bool, centers []int) {
	if len(centers) == 0 {
		return
	}
	last := len(centers) - 1
	for i, cr := range centers {
		for j, cc := range centers {
			if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
				continue
			}
			for dr := -2; dr <= 2; dr++ {
				for dc := -2; dc <= 2; dc++ {
					ar, ac := dr, dc
					if ar < 0 {
						ar = -ar
					}
					if ac < 0 {
						ac = -ac
					}
					m := ar
					if ac > m {
						m = ac
					}
					setFn(grid, fnMask, cr+dr, cc+dc, m != 1)
				}
			}
		}
	}
}

func reserveFormatAndVersion(grid, fnMask [][]bool, size, ver int) {
	for i := 0; i <= 8; i++ {
		if i != 6 {
			fnMask[8][i] = true
			fnMask[i][8] = true
		}
	}
	for i := size - 8; i < size; i++ {
		fnMask[8][i] = true
		fnMask[i][8] = true
	}
	// Fixed dark module
	setFn(grid, fnMask, size-8, 8, true)

	if ver >= 7 {
		for i := 0; i < 6; i++ {
			for j := 0; j < 3; j++ {
				fnMask[size-11+j][i] = true
				fnMask[i][size-11+j] = true
			}
		}
	}
}

func placeDataBits(grid, fnMask [][]bool, size int, codewords []byte) {
	bitIdx := 0
	totalBits := len(codewords) * 8
	up := true
	for right := size - 1; right >= 1; right -= 2 {
		if right == 6 {
			right = 5
		}
		for step := 0; step < size; step++ {
			r := step
			if up {
				r = size - 1 - step
			}
			for dx := 0; dx < 2; dx++ {
				c := right - dx
				if fnMask[r][c] {
					continue
				}
				var bit bool
				if bitIdx < totalBits {
					bit = ((codewords[bitIdx>>3] >> uint(7-(bitIdx&7))) & 1) != 0
					bitIdx++
				}
				grid[r][c] = bit
			}
		}
		up = !up
	}
}

func applyMask(grid, fnMask [][]bool, size, mask int) {
	for r := 0; r < size; r++ {
		for c := 0; c < size; c++ {
			if fnMask[r][c] {
				continue
			}
			var inv bool
			switch mask {
			case 0:
				inv = (r+c)%2 == 0
			case 1:
				inv = r%2 == 0
			case 2:
				inv = c%3 == 0
			case 3:
				inv = (r+c)%3 == 0
			case 4:
				inv = (r/2+c/3)%2 == 0
			case 5:
				inv = (r*c)%2+(r*c)%3 == 0
			case 6:
				inv = ((r*c)%2+(r*c)%3)%2 == 0
			case 7:
				inv = ((r+c)%2+(r*c)%3)%2 == 0
			}
			if inv {
				grid[r][c] = !grid[r][c]
			}
		}
	}
}

func formatBitsL(mask int) int {
	// EC Level L = 01
	data := (0x01 << 3) | (mask & 0x07)
	rem := data
	for i := 0; i < 10; i++ {
		rem = (rem << 1) ^ ((rem >> 9) * 0x537)
	}
	return ((data << 10) | rem) ^ 0x5412
}

func writeFormatBits(grid [][]bool, size, mask int) {
	bits := formatBitsL(mask)
	bit := func(i int) bool { return ((bits >> uint(i)) & 1) != 0 }

	// Top-left copy (MSB bit 14 -> LSB bit 0)
	grid[8][0] = bit(14)
	grid[8][1] = bit(13)
	grid[8][2] = bit(12)
	grid[8][3] = bit(11)
	grid[8][4] = bit(10)
	grid[8][5] = bit(9)
	grid[8][7] = bit(8)
	grid[8][8] = bit(7)
	grid[7][8] = bit(6)
	grid[5][8] = bit(5)
	grid[4][8] = bit(4)
	grid[3][8] = bit(3)
	grid[2][8] = bit(2)
	grid[1][8] = bit(1)
	grid[0][8] = bit(0)

	// Second copy (bottom-left vertical + top-right horizontal)
	for i := 0; i < 7; i++ {
		grid[size-1-i][8] = bit(14 - i)
	}
	for i := 0; i < 8; i++ {
		grid[8][size-8+i] = bit(7 - i)
	}
	grid[size-8][8] = true
}

func versionBits(ver int) int {
	rem := ver
	for i := 0; i < 12; i++ {
		rem = (rem << 1) ^ ((rem >> 11) * 0x1f25)
	}
	return (ver << 12) | rem
}

func writeVersionBits(grid [][]bool, size, ver int) {
	bits := versionBits(ver)
	for i := 0; i < 18; i++ {
		b := ((bits >> uint(i)) & 1) != 0
		a := size - 11 + i%3
		c := i / 3
		grid[a][c] = b
		grid[c][a] = b
	}
}

func evaluatePenalty(grid [][]bool, size int) int {
	score := 0
	// Rule 1: 5+ same-color runs in rows & cols
	for r := 0; r < size; r++ {
		run := 1
		for c := 1; c < size; c++ {
			if grid[r][c] == grid[r][c-1] {
				run++
				if run == 5 {
					score += 3
				} else if run > 5 {
					score++
				}
			} else {
				run = 1
			}
		}
	}
	for c := 0; c < size; c++ {
		run := 1
		for r := 1; r < size; r++ {
			if grid[r][c] == grid[r-1][c] {
				run++
				if run == 5 {
					score += 3
				} else if run > 5 {
					score++
				}
			} else {
				run = 1
			}
		}
	}
	// Rule 2: 2x2 blocks
	for r := 0; r < size-1; r++ {
		for c := 0; c < size-1; c++ {
			v := grid[r][c]
			if grid[r][c+1] == v && grid[r+1][c] == v && grid[r+1][c+1] == v {
				score += 3
			}
		}
	}
	// Rule 4: dark ratio balance
	dark := 0
	for r := 0; r < size; r++ {
		for c := 0; c < size; c++ {
			if grid[r][c] {
				dark++
			}
		}
	}
	total := size * size
	pct := (dark * 100) / total
	diff := pct - 50
	if diff < 0 {
		diff = -diff
	}
	score += (diff / 5) * 10
	return score
}
