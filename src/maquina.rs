// O estado de energia da máquina que não é do system76-power: a trava da
// bateria, a economia do Wi-Fi, o EEE do cabo e o Boost da GPU. Quem lê e quem
// aplica é o MeowSystem (`energia.sh estado` e o verbo `energia-aplicar` da
// ponte root); sem ele, o `aurora-energia` do Ritual; o applet só os chama.
// Atrás de um trait, como o `Energia`: teste nenhum roda o comando de verdade
// nem o sudo.

use std::future::Future;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::energia::Resultado;
use crate::modelo::{Curva, Perfil};

pub const ESTADO_MEOW: &str = "/usr/local/lib/meowsystem/energia.sh";
pub const PONTE_MEOW: &str = "/usr/local/lib/meowsystem/ponte_root.sh";
pub const COMANDO_RITUAL: &str = "/usr/local/bin/aurora-energia";
const PRAZO_ESTADO: Duration = Duration::from_secs(4);
const PRAZO_APLICAR: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trava {
    Trava80,
    Livre,
    Furada,
    SemSuporte,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wifi {
    Off,
    On,
    Desconectado,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cabo {
    Mbps(u32),
    Desligado,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eee {
    Off,
    On,
    SemSuporte,
}

/// Cada campo é `None` quando a linha não veio: não se aplica a esta máquina.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EstadoMaquina {
    pub bateria: Option<Trava>,
    pub carga: Option<u8>,
    pub wifi: Option<Wifi>,
    pub cabo: Option<Cabo>,
    pub cabo_eee: Option<Eee>,
    pub gpu_boost: Option<bool>,
    pub gpu_limite: Option<String>,
    /// A curva escolhida em cada perfil, na ordem de `Perfil::TODOS`; só onde o
    /// NBFC comanda as ventoinhas.
    pub curvas: [Option<Curva>; 3],
}

impl EstadoMaquina {
    pub fn do_comando(saida: &str) -> Self {
        let mut e = Self::default();
        for linha in saida.lines() {
            let Some((chave, valor)) = linha.split_once('=') else {
                continue;
            };
            let valor = valor.trim();
            match chave.trim() {
                "bateria" => {
                    e.bateria = match valor {
                        "trava80" => Some(Trava::Trava80),
                        "livre" => Some(Trava::Livre),
                        "furada" => Some(Trava::Furada),
                        "sem-suporte" => Some(Trava::SemSuporte),
                        _ => None,
                    }
                }
                "bateria_carga" => e.carga = valor.parse::<u8>().ok().filter(|c| *c <= 100),
                "wifi" => {
                    e.wifi = match valor {
                        "off" => Some(Wifi::Off),
                        "on" => Some(Wifi::On),
                        "desconectado" => Some(Wifi::Desconectado),
                        _ => None,
                    }
                }
                "cabo" => {
                    e.cabo = match valor {
                        "desligado" => Some(Cabo::Desligado),
                        v => v.parse::<u32>().ok().map(Cabo::Mbps),
                    }
                }
                "cabo_eee" => {
                    e.cabo_eee = match valor {
                        "off" => Some(Eee::Off),
                        "on" => Some(Eee::On),
                        "sem-suporte" => Some(Eee::SemSuporte),
                        _ => None,
                    }
                }
                "gpu_boost" => {
                    e.gpu_boost = match valor {
                        "on" => Some(true),
                        "off" => Some(false),
                        _ => None,
                    }
                }
                "gpu_limite" => e.gpu_limite = (!valor.is_empty()).then(|| valor.to_string()),
                c => {
                    let perfil = c.strip_prefix("ventoinha_");
                    if let Some(i) = Perfil::TODOS.iter().position(|p| Some(p.para_conf()) == perfil) {
                        e.curvas[i] = Curva::do_conf(valor);
                    }
                }
            }
        }
        e
    }

    pub fn curva_do(&self, perfil: Perfil) -> Option<Curva> {
        let i = Perfil::TODOS.iter().position(|p| *p == perfil)?;
        self.curvas[i]
    }

    #[cfg(test)]
    pub fn vazio(&self) -> bool {
        *self == Self::default()
    }

    /// Uma linha por chave presente, na ordem do menu.
    pub fn linhas(&self) -> Vec<Linha> {
        [self.linha_bateria(), self.linha_wifi(), self.linha_cabo(), self.linha_boost()]
            .into_iter()
            .flatten()
            .collect()
    }

    fn linha_bateria(&self) -> Option<Linha> {
        let carga = self.carga.map(|c| format!("{c}%"));
        let (trava, alerta, dica) = match self.bateria {
            Some(Trava::Trava80) => (Some("Trava 80%".to_string()), false, "A carga para em 80%: a bateria dura mais"),
            Some(Trava::Livre) => (Some("Livre".to_string()), true, "Sem trava: a bateria carrega até 100%"),
            Some(Trava::Furada) => (Some("Furada".to_string()), true, "A trava está ligada e a bateria carrega acima do limite"),
            Some(Trava::SemSuporte) | None => (None, false, "Carga da bateria"),
        };
        let valor = juntar([trava, carga])?;
        Some(Linha { selo: Selo::Tema("battery-level-80-charging-symbolic"), rotulo: "Bateria", valor, alerta, dica })
    }

    fn linha_wifi(&self) -> Option<Linha> {
        let (valor, alerta, dica) = match self.wifi? {
            Wifi::Off => ("Economia desligada", false, "A placa não dorme entre pacotes"),
            Wifi::On => ("Economia ligada", true, "A economia do Wi-Fi aumenta a latência"),
            Wifi::Desconectado => ("Desconectado", false, "Sem rede Wi-Fi conectada"),
        };
        Some(Linha { selo: Selo::Tema("network-wireless-symbolic"), rotulo: "Wi-Fi", valor: valor.into(), alerta, dica })
    }

    fn linha_cabo(&self) -> Option<Linha> {
        let velocidade = self.cabo.map(|c| match c {
            Cabo::Mbps(v) => format!("{v} Mb/s"),
            Cabo::Desligado => "Desligado".to_string(),
        });
        let (eee, alerta) = match self.cabo_eee {
            Some(Eee::On) => (Some("EEE ligado".to_string()), true),
            Some(Eee::Off) => (Some("EEE desligado".to_string()), false),
            Some(Eee::SemSuporte) | None => (None, false),
        };
        let dica = if alerta { "O EEE do cabo adiciona atraso ao acordar o enlace" } else { "Velocidade do cabo de rede" };
        Some(Linha {
            selo: Selo::Tema("network-wired-symbolic"),
            rotulo: "Cabo",
            valor: juntar([velocidade, eee])?,
            alerta,
            dica,
        })
    }

    fn linha_boost(&self) -> Option<Linha> {
        let boost = self.gpu_boost?;
        let valor = juntar([Some(if boost { "Ligado" } else { "Desligado" }.to_string()), self.gpu_limite.clone()])?;
        let dica = if boost { "O Boost dinâmico libera o limite de potência da GPU" } else { "Sem o Boost, a GPU fica no limite de base" };
        Some(Linha { selo: Selo::Gpu, rotulo: "Boost da GPU", valor, alerta: !boost, dica })
    }
}

fn juntar<const N: usize>(partes: [Option<String>; N]) -> Option<String> {
    let v: Vec<String> = partes.into_iter().flatten().collect();
    (!v.is_empty()).then(|| v.join(" · "))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selo {
    Tema(&'static str),
    Gpu,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linha {
    pub selo: Selo,
    pub rotulo: &'static str,
    pub valor: String,
    pub alerta: bool,
    pub dica: &'static str,
}

pub trait Maquina: Clone + Send + Sync + 'static {
    /// A saída bruta do `estado`; `None` quando o comando não existe ou não responde.
    fn estado(&self) -> impl Future<Output = Option<String>> + Send;
    fn aplicar(&self) -> impl Future<Output = Resultado<()>> + Send;
    fn trocar_curva(&self, perfil: Perfil, curva: Curva) -> impl Future<Output = Resultado<()>> + Send;
}

/// Grava a curva do perfil e relê a máquina, com o erro quando houve.
pub async fn escolher_curva<M: Maquina>(m: &M, perfil: Perfil, curva: Curva) -> (EstadoMaquina, Option<String>) {
    let erro = m.trocar_curva(perfil, curva).await.err();
    (ler(m).await, erro)
}

pub async fn ler<M: Maquina>(m: &M) -> EstadoMaquina {
    m.estado().await.map(|s| EstadoMaquina::do_comando(&s)).unwrap_or_default()
}

/// Só o Desempenho pede que se ajuste a máquina; depois de aplicar, relê.
pub async fn depois_do_perfil<M: Maquina>(m: &M, perfil: Perfil) -> Option<EstadoMaquina> {
    if perfil != Perfil::Desempenho {
        return None;
    }
    let _ = m.aplicar().await;
    Some(ler(m).await)
}

/// Os comandos de verdade. O do MeowSystem vence o do Ritual; o `aplicar`
/// passa pelo `sudo -n`, liberado sem senha só para o verbo `energia-aplicar`
/// da ponte (ou, no Ritual, para o `aurora-energia aplicar`).
#[derive(Clone, Debug)]
pub struct Comandos {
    estado_meow: PathBuf,
    ponte_meow: PathBuf,
    ritual: PathBuf,
    meow: Vec<PathBuf>,
}

impl Default for Comandos {
    fn default() -> Self {
        let lar = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/meow"));
        Self {
            estado_meow: ESTADO_MEOW.into(),
            ponte_meow: PONTE_MEOW.into(),
            ritual: COMANDO_RITUAL.into(),
            meow: lar.into_iter().chain([PathBuf::from("/usr/bin/meow")]).collect(),
        }
    }
}

impl Comandos {
    #[cfg(test)]
    pub fn em(estado_meow: impl Into<PathBuf>, ponte_meow: impl Into<PathBuf>, ritual: impl Into<PathBuf>) -> Self {
        Self { estado_meow: estado_meow.into(), ponte_meow: ponte_meow.into(), ritual: ritual.into(), meow: Vec::new() }
    }

    fn para_curva(&self, perfil: Perfil, curva: Curva) -> Option<Command> {
        let mut c = Command::new(self.meow.iter().find(|m| m.exists())?);
        c.args(["ventoinhas", perfil.para_conf(), curva.para_conf()]);
        Some(c)
    }

    fn para_estado(&self) -> Option<Command> {
        let caminho = [&self.estado_meow, &self.ritual].into_iter().find(|c| c.exists())?;
        let mut c = Command::new(caminho);
        c.arg("estado");
        Some(c)
    }

    fn para_aplicar(&self) -> Option<Command> {
        let mut c = Command::new("sudo");
        c.arg("-n");
        if self.estado_meow.exists() && self.ponte_meow.exists() {
            c.arg(&self.ponte_meow).arg("energia-aplicar");
        } else if self.ritual.exists() {
            c.arg(&self.ritual).arg("aplicar");
        } else {
            return None;
        }
        Some(c)
    }
}

impl Maquina for Comandos {
    async fn estado(&self) -> Option<String> {
        let comando = self.para_estado()?;
        tokio::task::spawn_blocking(move || rodar(comando, PRAZO_ESTADO).filter(|s| !s.trim().is_empty()))
            .await
            .ok()
            .flatten()
    }

    async fn aplicar(&self) -> Resultado<()> {
        let comando = self.para_aplicar().ok_or_else(|| "nem o MeowSystem nem o Ritual têm o comando de energia".to_string())?;
        tokio::task::spawn_blocking(move || {
            rodar(comando, PRAZO_APLICAR).map(|_| ()).ok_or_else(|| "o comando de energia aplicar falhou".to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn trocar_curva(&self, perfil: Perfil, curva: Curva) -> Resultado<()> {
        let comando = self.para_curva(perfil, curva).ok_or_else(|| "o comando meow não está instalado".to_string())?;
        tokio::task::spawn_blocking(move || {
            rodar(comando, PRAZO_APLICAR).map(|_| ()).ok_or_else(|| "a curva das ventoinhas não entrou".to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

/// A saída do comando se ele sair 0 dentro do prazo; o que passar do prazo é morto.
fn rodar(mut comando: Command, prazo: Duration) -> Option<String> {
    let mut filho = comando
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let inicio = Instant::now();
    loop {
        match filho.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if inicio.elapsed() >= prazo => {
                let _ = filho.kill();
                let _ = filho.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut saida = String::new();
    filho.stdout.take()?.read_to_string(&mut saida).ok()?;
    Some(saida)
}

#[cfg(test)]
pub mod falso {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    pub struct Falso {
        pub saida: Option<String>,
        pub chamadas: Arc<Mutex<Vec<&'static str>>>,
    }

    impl Falso {
        pub fn com(saida: &str) -> Self {
            Self { saida: Some(saida.into()), ..Self::default() }
        }

        pub fn chamadas(&self) -> Vec<&'static str> {
            self.chamadas.lock().unwrap().clone()
        }
    }

    impl Maquina for Falso {
        async fn estado(&self) -> Option<String> {
            self.chamadas.lock().unwrap().push("estado");
            self.saida.clone()
        }

        async fn aplicar(&self) -> Resultado<()> {
            self.chamadas.lock().unwrap().push("aplicar");
            Ok(())
        }

        async fn trocar_curva(&self, _: Perfil, curva: Curva) -> Resultado<()> {
            self.chamadas.lock().unwrap().push(curva.para_conf());
            if self.saida.is_some() { Ok(()) } else { Err("não entrou".into()) }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::falso::Falso;
    use super::*;
    use crate::energia::falso::ja;

    fn esperar<F: Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
    }

    const COMPLETO: &str = "bateria=trava80\nbateria_carga=87\nbateria_status=Charging\nwifi=off\nwifi_placa=wlan0\n\
        cabo=1000\ncabo_eee=off\ngpu_boost=on\ngpu_limite=91.86/95 W\n";

    #[test]
    fn o_parser_le_cada_chave_do_contrato() {
        let e = EstadoMaquina::do_comando(COMPLETO);
        assert_eq!(
            e,
            EstadoMaquina {
                bateria: Some(Trava::Trava80),
                carga: Some(87),
                wifi: Some(Wifi::Off),
                cabo: Some(Cabo::Mbps(1000)),
                cabo_eee: Some(Eee::Off),
                gpu_boost: Some(true),
                gpu_limite: Some("91.86/95 W".into()),
                curvas: [None; 3],
            }
        );
    }

    #[test]
    fn chave_desconhecida_e_linha_torta_sao_ignoradas() {
        let e = EstadoMaquina::do_comando("futuro=1\nlixo sem igual\n=vazio\nwifi=on\nbateria=talvez\nbateria_carga=300\ncabo=rápido\n\n");
        assert_eq!(e, EstadoMaquina { wifi: Some(Wifi::On), ..EstadoMaquina::default() });
    }

    #[test]
    fn espaco_em_volta_e_a_ultima_chave_repetida_valem() {
        let e = EstadoMaquina::do_comando("  wifi = on \r\nwifi=desconectado\r\ncabo=desligado");
        assert_eq!((e.wifi, e.cabo), (Some(Wifi::Desconectado), Some(Cabo::Desligado)));
    }

    #[test]
    fn comando_ausente_ou_mudo_nao_da_dado_nenhum() {
        assert!(ja(ler(&Falso::default())).vazio());
        assert!(ja(ler(&Falso::com(""))).vazio());
        let ausente = Comandos::em("/nao/existe/energia.sh", "/nao/existe/ponte", "/nao/existe/aurora-energia");
        assert_eq!(esperar(ausente.estado()), None);
        assert!(esperar(ausente.aplicar()).is_err());
        assert!(esperar(ler(&ausente)).linhas().is_empty());
    }

    fn faz(pasta: &std::path::Path, nome: &str, corpo: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = pasta.join(nome);
        std::fs::write(&p, corpo).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn pasta(nome: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("performance-{nome}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn argumentos(c: &Command) -> Vec<String> {
        std::iter::once(c.get_program()).chain(c.get_args()).map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn o_comando_le_a_saida_e_sai_com_prazo() {
        let p = pasta("le");
        let bom = faz(&p, "bom", "#!/bin/sh\n[ \"$1\" = estado ] && printf 'wifi=on\\n'\n");
        let ruim = faz(&p, "ruim", "#!/bin/sh\nexit 1\n");
        let mudo = faz(&p, "mudo", "#!/bin/sh\nexit 0\n");
        let sem = |c: &PathBuf| Comandos::em("/nao/existe", "/nao/existe", c);
        assert_eq!(esperar(sem(&bom).estado()).as_deref(), Some("wifi=on\n"));
        assert_eq!(esperar(sem(&ruim).estado()), None);
        assert_eq!(esperar(sem(&mudo).estado()), None);
        let lento = faz(&p, "lento", "#!/bin/sh\nsleep 5\n");
        let t = Instant::now();
        assert_eq!(rodar(Command::new(&lento), Duration::from_millis(200)), None);
        assert!(t.elapsed() < Duration::from_secs(3));
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn o_estado_do_meowsystem_vence_o_do_ritual() {
        let p = pasta("estado");
        let meow = faz(&p, "energia.sh", "#!/bin/sh\n[ \"$1\" = estado ] && printf 'bateria=furada\\n'\n");
        let ritual = faz(&p, "aurora-energia", "#!/bin/sh\n[ \"$1\" = estado ] && printf 'bateria=trava80\\n'\n");
        let os_dois = Comandos::em(&meow, "/nao/existe", &ritual);
        assert_eq!(esperar(os_dois.estado()).as_deref(), Some("bateria=furada\n"));
        let so_ritual = Comandos::em("/nao/existe", "/nao/existe", &ritual);
        assert_eq!(esperar(so_ritual.estado()).as_deref(), Some("bateria=trava80\n"));
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn o_aplicar_vai_pela_ponte_do_meowsystem_e_so_sem_ela_pelo_ritual() {
        let p = pasta("aplicar");
        let meow = faz(&p, "energia.sh", "#!/bin/sh\n");
        let ponte = faz(&p, "ponte_root.sh", "#!/bin/sh\n");
        let ritual = faz(&p, "aurora-energia", "#!/bin/sh\n");
        let esperado_ponte = ["sudo".to_string(), "-n".into(), ponte.display().to_string(), "energia-aplicar".into()];
        let os_dois = Comandos::em(&meow, &ponte, &ritual);
        assert_eq!(argumentos(&os_dois.para_aplicar().unwrap()), esperado_ponte);
        let sem_meow = Comandos::em("/nao/existe", &ponte, &ritual);
        assert_eq!(argumentos(&sem_meow.para_aplicar().unwrap()), ["sudo", "-n", &ritual.display().to_string(), "aplicar"]);
        let so_ritual = Comandos::em("/nao/existe", "/nao/existe", &ritual);
        assert_eq!(argumentos(&so_ritual.para_aplicar().unwrap())[2..], [ritual.display().to_string(), "aplicar".into()]);
        assert!(Comandos::em("/nao/existe", "/nao/existe", "/nao/existe").para_aplicar().is_none());
        let _ = std::fs::remove_dir_all(&p);
    }

    fn rotulos(e: &EstadoMaquina) -> Vec<&'static str> {
        e.linhas().iter().map(|l| l.rotulo).collect()
    }

    #[test]
    fn so_aparece_a_linha_de_chave_presente() {
        assert_eq!(rotulos(&EstadoMaquina::do_comando(COMPLETO)), ["Bateria", "Wi-Fi", "Cabo", "Boost da GPU"]);
        assert_eq!(rotulos(&EstadoMaquina::do_comando("wifi=off\n")), ["Wi-Fi"]);
        assert_eq!(rotulos(&EstadoMaquina::do_comando("gpu_boost=off\ncabo_eee=on\n")), ["Cabo", "Boost da GPU"]);
        assert_eq!(rotulos(&EstadoMaquina::do_comando("bateria=sem-suporte\n")), Vec::<&str>::new());
        assert_eq!(rotulos(&EstadoMaquina::do_comando("gpu_limite=60/95 W\nwifi_placa=wlan0\n")), Vec::<&str>::new());
        assert!(EstadoMaquina::default().linhas().is_empty());
    }

    #[test]
    fn os_valores_das_linhas_saem_como_o_menu_mostra() {
        let l = EstadoMaquina::do_comando(COMPLETO).linhas();
        let valores: Vec<&str> = l.iter().map(|l| l.valor.as_str()).collect();
        assert_eq!(valores, ["Trava 80% · 87%", "Economia desligada", "1000 Mb/s · EEE desligado", "Ligado · 91.86/95 W"]);
        assert!(l.iter().all(|l| !l.alerta));
        let so_carga = EstadoMaquina::do_comando("bateria=sem-suporte\nbateria_carga=55\n").linhas();
        assert_eq!(so_carga[0].valor, "55%");
    }

    #[test]
    fn a_trava_furada_acende_o_alerta_com_a_carga() {
        let l = EstadoMaquina::do_comando("bateria=furada\nbateria_carga=95\n").linhas();
        assert_eq!((l[0].valor.as_str(), l[0].alerta), ("Furada · 95%", true));
    }

    #[test]
    fn estado_ruim_acende_o_alerta_e_so_ele() {
        let ruim = EstadoMaquina::do_comando("bateria=livre\nbateria_carga=100\nwifi=on\ncabo=100\ncabo_eee=on\ngpu_boost=off\n");
        assert!(ruim.linhas().iter().all(|l| l.alerta), "{:?}", ruim.linhas());
        let desconectado = EstadoMaquina::do_comando("wifi=desconectado\ncabo=desligado\n");
        assert!(desconectado.linhas().iter().all(|l| !l.alerta));
    }

    #[test]
    fn desempenho_dispara_o_aplicar_e_rele_e_o_resto_nao() {
        let f = Falso::com("wifi=off\n");
        assert_eq!(ja(depois_do_perfil(&f, Perfil::Equilibrado)), None);
        assert_eq!(ja(depois_do_perfil(&f, Perfil::Economia)), None);
        assert!(f.chamadas().is_empty());
        let lido = ja(depois_do_perfil(&f, Perfil::Desempenho)).unwrap();
        assert_eq!(lido.wifi, Some(Wifi::Off));
        assert_eq!(f.chamadas(), ["aplicar", "estado"]);
    }

    #[test]
    fn cada_perfil_traz_a_sua_curva_e_sem_nbfc_nao_ha_curva() {
        let e = EstadoMaquina::do_comando(
            "ventoinha=moderada\nventoinha_desempenho=original\nventoinha_equilibrado=moderada\nventoinha_economia=turbo\n",
        );
        assert_eq!(e.curva_do(Perfil::Desempenho), Some(Curva::Original));
        assert_eq!(e.curva_do(Perfil::Equilibrado), Some(Curva::Moderada));
        assert_eq!(e.curva_do(Perfil::Economia), None);
        let sem = EstadoMaquina::do_comando(COMPLETO);
        assert!(Perfil::TODOS.iter().all(|p| sem.curva_do(*p).is_none()));
    }

    #[test]
    fn escolher_a_curva_grava_e_rele_e_o_erro_chega_a_tela() {
        let f = Falso::com("ventoinha_economia=moderada\n");
        let (e, erro) = ja(escolher_curva(&f, Perfil::Economia, Curva::Moderada));
        assert_eq!((e.curva_do(Perfil::Economia), erro), (Some(Curva::Moderada), None));
        assert_eq!(f.chamadas(), ["moderada", "estado"]);
        let (_, erro) = ja(escolher_curva(&Falso::default(), Perfil::Economia, Curva::Moderada));
        assert!(erro.is_some());
    }

    #[test]
    fn a_curva_vai_pelo_primeiro_meow_que_existe() {
        let p = pasta("curva");
        let meow = faz(&p, "meow", "#!/bin/sh\n");
        let mut c = Comandos::em("/nao/existe", "/nao/existe", "/nao/existe");
        assert!(c.para_curva(Perfil::Economia, Curva::Silenciosa).is_none());
        c.meow = vec!["/nao/existe/meow".into(), meow.clone()];
        assert_eq!(
            argumentos(&c.para_curva(Perfil::Economia, Curva::Silenciosa).unwrap()),
            [meow.display().to_string(), "ventoinhas".into(), "economia".into(), "silenciosa".into()]
        );
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn comando_ausente_depois_do_desempenho_devolve_estado_vazio_sem_quebrar() {
        let lido = ja(depois_do_perfil(&Falso::default(), Perfil::Desempenho)).unwrap();
        assert!(lido.vazio());
    }
}
