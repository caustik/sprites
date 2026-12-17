//! Shared palette and original artwork for native icons and Windows resources.

const ORANGE: u32 = 0xf57a2c;

pub(crate) fn pixels<'a, const N: usize>(rows: &'a [&[u8; N]; N], accent: u32) -> impl Iterator<Item = u32> + 'a {
    rows.iter().flat_map(|row| row.iter()).map(move |pixel| {
        let rgb = match pixel {
            b'#' => 0x281d36,
            b'o' => accent,
            b'y' => 0xffa342,
            b'r' => 0xbd4933,
            b'w' => 0xfff3d2,
            b'*' => 0xffffff,
            b't' => 0x35d6bd,
            b's' => 0x19989a,
            _ => return 0,
        };
        0xff000000 | rgb
    })
}

pub(crate) fn fox(size: usize, paused: bool) -> (usize, Vec<u32>) {
    if size >= 24 {
        let mut rows = [
            b"  ###              ###  ",
            b" #oyo#            #oyo# ",
            b" #oooo#          #oooo# ",
            b" #orryo#        #oyrro# ",
            b" #orwryo########oyrwro# ",
            b" #orwroooyyyyyoooorwro# ",
            b" #orroyyyyoooooooorrro# ",
            b" #oooyyyoooooooooooooo# ",
            b"  #ooooooooooooooooor#  ",
            b"  #oooooooowwooooooor#  ",
            b" #oooo###owwwwo###ooor# ",
            b" #roo####wwwwww####oor# ",
            b"#roo##**#wwwwww##**#oor#",
            b"#rroo####wwwwww####oorr#",
            b"#rrww###www##www###wwrr#",
            b" #wwwwwwww####wwwwwwww# ",
            b"  #wwwwwwww##wwwwwwww#  ",
            b"   ##wwwwwwwwwwwwww##   ",
            b"     ###wwwwwwww###     ",
            b"     #tt########ss#     ",
            b"     #ttttttttttss#     ",
            b"      #ssttttttss#      ",
            b"       ##ssssss##       ",
            b"         ######         ",
        ];
        if paused {
            rows[10] = b" #oooooooowwwwooooooor# ";
            rows[11] = b" #roooooowwwwwwoooooor# ";
            rows[12] = b"#rooo###owwwwwwo###ooor#";
            rows[13] = b"#rro#####wwwwww#####orr#";
            rows[14] = b"#rrwwwwwwww##wwwwwwwwrr#";
        }
        return (24, pixels(&rows, ORANGE).collect());
    }
    let mut rows = [
        b" ##          ## ",
        b" #o#        #o# ",
        b" #yr##    ##ry# ",
        b" #yro######ory# ",
        b" #rooyyyooooor# ",
        b"  #oyyooooooo#  ",
        b" #oooooooooorr# ",
        b" #oo##owwo##or# ",
        b"#roo#*wwww#*orr#",
        b"#rrw##w##w##wrr#",
        b" #wwwww##wwwww# ",
        b"  #wwwwwwwwww#  ",
        b"   ##wwwwww##   ",
        b"    #t####ts#   ",
        b"    #ssttts#    ",
        b"     ######     ",
    ];
    if paused {
        rows[7] = b" #ooooowwoooor# ";
        rows[8] = b"#ro###wwww###or#";
        rows[9] = b"#rrwwww##wwwwrr#";
    }
    (16, pixels(&rows, ORANGE).collect())
}

// At larger sizes Pip's scarf has room to flutter.
fn large() -> Vec<u32> {
    let rows = [
        b"   ###                    ###   ",
        b"  #oyo#                  #oyo#  ",
        b" ##oyyo#                #oyyo## ",
        b" #ooyyyo#              #oyyyoo# ",
        b" #orrooyo#            #oyoorro# ",
        b" #orwrooyo############oyoorwro# ",
        b" #orwwrooyyyyyyyoooooooorrwwro# ",
        b" #orwwwrooyyyooooooooooorwwwro# ",
        b" #orwwrooyyoooooooooooooorwwro# ",
        b" #orwrooyooooooooooooooooorwro# ",
        b" #orrooyooooooooooooooooooorro# ",
        b"  #oooyoooooooooooooooooooooo#  ",
        b"  #oooooooooooowwooooooooooor#  ",
        b" #oooooooooooowwwwoooooooooooo# ",
        b" #ooooo###ooowwwwwwooo###ooooo# ",
        b" #roo######owwwwwwwwo######oor# ",
        b"#roo###**##wwwwwwwwww##**###oor#",
        b"#roo###**##wwwwwwwwww##**###oor#",
        b"#rroo######wwwwwwwwww######oorr#",
        b"#rrwww####wwww####wwww####wwwrr#",
        b" #rwwwwwwwwww######wwwwwwwwwwr# ",
        b"  #wwwwwwwwwww####wwwwwwwwwww#  ",
        b"   ##wwwwwwwwww##wwwwwwwwww##   ",
        b"     ##wwwwwwwwwwwwwwwwww##  ## ",
        b"      #s###wwwwwwwwww###s####tt#",
        b"      #ttts##########stttsstttt#",
        b"      #ttttttttttttttttttssss## ",
        b"       #sttttttttttttttsstttt#  ",
        b"        ##sssttttttsss###tttt#  ",
        b"          ############   ##ss#  ",
        b"                           ##   ",
        b"                                ",
    ];
    pixels(&rows, ORANGE).collect()
}

// Export discrete icon sizes with whole blocks and transparent margins.
// This is application artwork, independent of sprite pack playback.
pub(crate) fn application(size: usize) -> Vec<u32> {
    let (side, source) = if size >= 32 && size / 32 * 32 >= size / 24 * 24 { (32, large()) } else { fox(size, false) };
    let block = size / side;
    let margin = (size - side * block) / 2;
    let mut image = vec![0; size * size];
    for y in 0..side * block {
        for x in 0..side * block {
            image[(margin + y) * size + margin + x] = source[(y / block) * side + x / block];
        }
    }
    image
}
